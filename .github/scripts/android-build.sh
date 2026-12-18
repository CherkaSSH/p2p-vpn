#!/usr/bin/env bash
set -euo pipefail

sdk=${ANDROID_HOME:-${ANDROID_SDK_ROOT:-/usr/local/lib/android/sdk}}
export ANDROID_HOME="$sdk"
export ANDROID_SDK_ROOT="$sdk"

ndk_version=28.2.13676358
build_tools_version=36.0.0
platform_version=android-37.0

missing=()
[[ -d "$sdk/platforms/$platform_version" ]] || missing+=("platforms;$platform_version")
[[ -d "$sdk/build-tools/$build_tools_version" ]] || missing+=("build-tools;$build_tools_version")
[[ -d "$sdk/ndk/$ndk_version" ]] || missing+=("ndk;$ndk_version")

if ((${#missing[@]} > 0)); then
  sdkmanager="$sdk/cmdline-tools/latest/bin/sdkmanager"
  if [[ ! -x $sdkmanager ]]; then
    echo "sdkmanager not found at $sdkmanager" >&2
    exit 1
  fi
  yes | "$sdkmanager" --sdk_root="$sdk" --licenses >/dev/null || true
  "$sdkmanager" --sdk_root="$sdk" "${missing[@]}"
fi

export ANDROID_NDK_HOME="$sdk/ndk/$ndk_version"
export BUILD_TOOLS_VERSION="$build_tools_version"

tmp=$(mktemp -d)
chmod 700 "$tmp"
trap 'rm -rf "$tmp"' EXIT

if [[ -n ${ANDROID_KEYSTORE_B64:-} ]]; then
  printf '%s' "$ANDROID_KEYSTORE_B64" | base64 -d > "$tmp/release.p12"
  chmod 600 "$tmp/release.p12"
  export ANDROID_KEYSTORE_PATH="$tmp/release.p12"
elif [[ ${REQUIRE_RELEASE_SIGNING:-0} == 1 ]]; then
  echo 'Missing ANDROID_KEYSTORE_B64 secret for release tag build.' >&2
  exit 1
fi

out="$PWD/p2p-vpn-android.apk"
APK_OUT="$out" GRADLE_TASK=assembleRelease bash android/build-apk.sh

"$sdk/build-tools/$build_tools_version/zipalign" -c -P 16 4 "$out"
badging=$("$sdk/build-tools/$build_tools_version/aapt2" dump badging "$out")
printf '%s\n' "$badging" | grep -q "package: name='tech.p2pvpn'"
printf '%s\n' "$badging" | grep -q "native-code: 'arm64-v8a' 'x86_64'"
