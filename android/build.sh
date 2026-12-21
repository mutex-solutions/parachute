#!/bin/sh
# Builds the Parachute Android app from a terminal: the Rust core as a .so, then the APK. No Android Studio.
#
# Needs: JDK 17+, rustup targets aarch64-linux-android and x86_64-linux-android, cargo-ndk,
# and an Android SDK ($ANDROID_HOME, default ~/Android/Sdk) with platforms/android-36,
# build-tools/36.0.0 and ndk/28.2.13676358.
#
# Gradle itself and everything Gradle downloads go to $PARACHUTE_ANDROID_TOOLS
# (default android/.tools, ignored by git), never to ~/.gradle or ~/.android.
set -eu
HERE="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
ROOT="$(dirname "$HERE")"
T="${PARACHUTE_ANDROID_TOOLS:-$HERE/.tools}"
export ANDROID_HOME="${ANDROID_HOME:-$HOME/Android/Sdk}"
export ANDROID_NDK_HOME="${ANDROID_NDK_HOME:-$ANDROID_HOME/ndk/28.2.13676358}"
export GRADLE_USER_HOME="$T/gradle-home" ANDROID_USER_HOME="$T/android-home"
GRADLE_VERSION=9.9.4
GRADLE_SHA256=b2e9488498a2495d12f499d55c9a16fc48b1961ef051d384e13276e333de9f9b
APK="$HERE/app/build/outputs/apk/debug/app-debug.apk"

mkdir -p "$T"
if [ ! -x "$T/gradle-$GRADLE_VERSION/bin/gradle" ]; then
  curl -sSfL -o "$T/gradle.zip" "https://services.gradle.org/distributions/gradle-$GRADLE_VERSION-bin.zip"
  echo "$GRADLE_SHA256  $T/gradle.zip" | sha256sum -c -
  unzip -q -o "$T/gradle.zip" -d "$T"
fi
echo "sdk.dir=$ANDROID_HOME" > "$HERE/local.properties"

# 1. Rust core (crates/parachute-android) -> app/src/main/jniLibs/<abi>/libparachute_android.so
(cd "$ROOT" && cargo ndk -t arm64-v8a -t x86_64 --platform 30 \
  -o "$HERE/app/src/main/jniLibs" build --release --locked -p parachute-android)

# 2. Kotlin app + the .so files -> the APK
(cd "$HERE" && "$T/gradle-$GRADLE_VERSION/bin/gradle" --no-daemon -q assembleDebug)

# 3. Checks: 16 KB alignment and signature
BT="$ANDROID_HOME/build-tools/36.0.0"
"$BT/zipalign" -c -P 16 4 "$APK"
"$BT/apksigner" verify "$APK"
echo "OK: $APK"
echo "Install:  adb install -r $APK"
