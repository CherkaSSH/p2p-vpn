#!/usr/bin/env bash
# Build a signed APK with the Android SDK, NDK, JDK 17 and Rust.
# rustup target add aarch64-linux-android x86_64-linux-android
# For release signing, set ANDROID_KEYSTORE_PATH, ANDROID_KEYSTORE_PASSWORD,
# ANDROID_KEY_ALIAS, and optionally ANDROID_KEY_PASSWORD.
set -euo pipefail
cd "$(dirname "$0")"
sdk=${ANDROID_HOME:-${ANDROID_SDK_ROOT:?set ANDROID_HOME to the Android SDK}}
tools="$sdk/build-tools/${BUILD_TOOLS_VERSION:-36.0.0}"
platform="$sdk/platforms/android-35/android.jar"
src=app/src/main
out=app/build/outputs/apk
mkdir -p "$out"
work=$(mktemp -d "$out/work.XXXXXX")
trap 'rm -rf "$work"' EXIT
mkdir "$work/classes" "$work/gen"

version_code=${ANDROID_VERSION_CODE:-$(sed -n "s/^[[:space:]]*versionCode[[:space:]]\+\([0-9]\+\).*/\1/p" app/build.gradle | head -n1)}
version_name=${ANDROID_VERSION_NAME:-$(sed -n "s/^[[:space:]]*versionName[[:space:]]\+['\"]\([^'\"]*\)['\"].*/\1/p" app/build.gradle | head -n1)}
: "${version_code:?could not read versionCode from app/build.gradle}"
: "${version_name:?could not read versionName from app/build.gradle}"

./build-native.sh "$PWD/$work/lib"
sed 's/<manifest /<manifest package="tech.p2pvpn" /' "$src/AndroidManifest.xml" > "$work/AndroidManifest.xml"
"$tools/aapt2" compile --dir "$src/res" -o "$work/res.zip"
"$tools/aapt2" link -I "$platform" --manifest "$work/AndroidManifest.xml" \
  --min-sdk-version 26 --target-sdk-version 35 \
  --version-code "$version_code" --version-name "$version_name" \
  --java "$work/gen" -o "$work/app.apk" "$work/res.zip"
find "$src/java" "$work/gen" -name '*.java' > "$work/sources"
javac -encoding UTF-8 -source 8 -target 8 -bootclasspath "$platform:$tools/core-lambda-stubs.jar" \
  -d "$work/classes" @"$work/sources"
jar cf "$work/classes.jar" -C "$work/classes" .
java -cp "$tools/lib/d8.jar" com.android.tools.r8.D8 --min-api 26 --lib "$platform" --output "$work" "$work/classes.jar"
zip -qj "$work/app.apk" "$work"/*.dex
(cd "$work" && zip -q0 app.apk lib/*/*.so)
"$tools/zipalign" -P 16 -f 4 "$work/app.apk" "$work/aligned.apk"

signer=(java -jar "$tools/lib/apksigner.jar")
if [[ -n ${ANDROID_KEYSTORE_PATH:-} ]]; then
  : "${ANDROID_KEYSTORE_PASSWORD:?set ANDROID_KEYSTORE_PASSWORD when ANDROID_KEYSTORE_PATH is set}"
  : "${ANDROID_KEY_ALIAS:?set ANDROID_KEY_ALIAS when ANDROID_KEYSTORE_PATH is set}"
  export ANDROID_KEYSTORE_PASSWORD
  export ANDROID_KEY_PASSWORD="${ANDROID_KEY_PASSWORD:-$ANDROID_KEYSTORE_PASSWORD}"
  apk="${APK_OUT:-$out/p2p-vpn.apk}"
  mkdir -p "$(dirname "$apk")"
  "${signer[@]}" sign \
    --ks "$ANDROID_KEYSTORE_PATH" \
    --ks-key-alias "$ANDROID_KEY_ALIAS" \
    --ks-pass env:ANDROID_KEYSTORE_PASSWORD \
    --key-pass env:ANDROID_KEY_PASSWORD \
    --v4-signing-enabled false \
    --out "$apk" "$work/aligned.apk"
else
  if [[ ${REQUIRE_RELEASE_SIGNING:-0} == 1 ]]; then
    echo 'Release signing required: set ANDROID_KEYSTORE_PATH, ANDROID_KEYSTORE_PASSWORD, and ANDROID_KEY_ALIAS.' >&2
    exit 1
  fi
  key="$out/debug.keystore"
  if [[ ! -f $key ]]; then
    keytool -genkeypair -keystore "$key" -alias androiddebugkey -keyalg RSA -keysize 2048 \
      -storepass android -keypass android -dname 'CN=Android Debug' -validity 3650
  fi
  apk="${APK_OUT:-$out/p2p-vpn-debug.apk}"
  mkdir -p "$(dirname "$apk")"
  "${signer[@]}" sign \
    --ks "$key" \
    --ks-pass pass:android \
    --v4-signing-enabled false \
    --out "$apk" "$work/aligned.apk"
fi
"${signer[@]}" verify --print-certs "$apk"
printf 'Built %s\n' "$(realpath "$apk")"
