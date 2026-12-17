#!/usr/bin/env bash
# Build a signed development APK with the Android SDK, NDK, JDK 17 and Rust.
# rustup target add aarch64-linux-android x86_64-linux-android
set -euo pipefail
cd "$(dirname "$0")"
sdk=${ANDROID_HOME:-${ANDROID_SDK_ROOT:?set ANDROID_HOME to the Android SDK}}
tools="$sdk/build-tools/${BUILD_TOOLS_VERSION:-36.0.0}"
platform="$sdk/platforms/android-35/android.jar"
src=app/src/main
out=app/build/preview
mkdir -p "$out"
work=$(mktemp -d "$out/work.XXXXXX")
trap 'rm -rf "$work"' EXIT
mkdir "$work/classes" "$work/gen"
./build-native.sh "$PWD/$work/lib"
sed 's/<manifest /<manifest package="io.p2pvpn.preview" /' "$src/AndroidManifest.xml" > "$work/AndroidManifest.xml"
"$tools/aapt2" compile --dir "$src/res" -o "$work/res.zip"
"$tools/aapt2" link -I "$platform" --manifest "$work/AndroidManifest.xml" \
  --min-sdk-version 26 --target-sdk-version 35 --version-code 3 --version-name 0.2.0 \
  --java "$work/gen" -o "$work/app.apk" "$work/res.zip"
find "$src/java" "$work/gen" -name '*.java' > "$work/sources"
javac -encoding UTF-8 -source 8 -target 8 -bootclasspath "$platform:$tools/core-lambda-stubs.jar" \
  -d "$work/classes" @"$work/sources"
jar cf "$work/classes.jar" -C "$work/classes" .
java -cp "$tools/lib/d8.jar" com.android.tools.r8.D8 --min-api 26 --lib "$platform" --output "$work" "$work/classes.jar"
zip -qj "$work/app.apk" "$work"/*.dex
(cd "$work" && zip -q0 app.apk lib/*/*.so)
"$tools/zipalign" -P 16 -f 4 "$work/app.apk" "$work/aligned.apk"
key="$out/debug.keystore"
if [[ ! -f $key ]]; then
  keytool -genkeypair -keystore "$key" -alias androiddebugkey -keyalg RSA -keysize 2048 \
    -storepass android -keypass android -dname 'CN=Android Debug' -validity 3650
fi
signer=(java -jar "$tools/lib/apksigner.jar")
apk="$out/p2p-vpn-preview.apk"
"${signer[@]}" sign --ks "$key" --ks-pass pass:android --out "$apk" "$work/aligned.apk"
"${signer[@]}" verify "$apk"
printf 'Built %s/%s\n' "$PWD" "$apk"
