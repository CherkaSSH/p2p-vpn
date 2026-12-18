#!/usr/bin/env bash
# Build a signed APK using Gradle (Kotlin + Jetpack Compose + Material 3 Expressive) and Rust.
# rustup target add aarch64-linux-android x86_64-linux-android
# For release signing, set ANDROID_KEYSTORE_PATH, ANDROID_KEYSTORE_PASSWORD,
# ANDROID_KEY_ALIAS, and optionally ANDROID_KEY_PASSWORD.
set -euo pipefail
cd "$(dirname "$0")"
sdk=${ANDROID_HOME:-${ANDROID_SDK_ROOT:?set ANDROID_HOME to the Android SDK}}
tools="$sdk/build-tools/${BUILD_TOOLS_VERSION:-36.0.0}"
out=app/build/outputs/apk
mkdir -p "$out"

export ANDROID_HOME="$sdk"
export ANDROID_SDK_ROOT="$sdk"

if [[ -n ${ANDROID_KEYSTORE_PATH:-} ]]; then
  : "${ANDROID_KEYSTORE_PASSWORD:?set ANDROID_KEYSTORE_PASSWORD when ANDROID_KEYSTORE_PATH is set}"
  : "${ANDROID_KEY_ALIAS:?set ANDROID_KEY_ALIAS when ANDROID_KEYSTORE_PATH is set}"
  export ANDROID_KEYSTORE_PASSWORD
  export ANDROID_KEY_PASSWORD="${ANDROID_KEY_PASSWORD:-$ANDROID_KEYSTORE_PASSWORD}"
  ./gradlew --no-daemon assembleRelease
  built="$out/release/app-release.apk"
  apk="${APK_OUT:-$out/p2p-vpn.apk}"
else
  if [[ ${REQUIRE_RELEASE_SIGNING:-0} == 1 ]]; then
    echo 'Release signing required: set ANDROID_KEYSTORE_PATH, ANDROID_KEYSTORE_PASSWORD, and ANDROID_KEY_ALIAS.' >&2
    exit 1
  fi
  task=${GRADLE_TASK:-assembleDebug}
  ./gradlew --no-daemon "$task"
  if [[ $task == assembleRelease ]]; then
    built="$out/release/app-release.apk"
  else
    built="$out/debug/app-debug.apk"
  fi
  apk="${APK_OUT:-$out/p2p-vpn-debug.apk}"
fi

mkdir -p "$(dirname "$apk")"
cp "$built" "$apk"
"$tools/zipalign" -c -P 16 4 "$apk"
java -jar "$tools/lib/apksigner.jar" verify --print-certs "$apk"
printf 'Built %s\n' "$(realpath "$apk")"
