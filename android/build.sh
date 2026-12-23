#!/bin/sh
# Builds the Parachute Android app from a terminal: the Rust core as a .so, then the APK. No Android Studio.
#
#   android/build.sh            debug APK (has the adb test receiver)
#   android/build.sh release    release APK, signed with the keystore named by ANDROID_KEYSTORE_FILE
#                               (+ ANDROID_KEYSTORE_PASSWORD, ANDROID_KEY_ALIAS, ANDROID_KEY_PASSWORD);
#                               without them it is signed with the debug key. See docs/maintainers/releasing.md.
#   android/build.sh test       only the Kotlin unit tests (no phone, no Rust build)
#
# The version is the workspace version in Cargo.toml; PARACHUTE_VERSION overrides it (CI: the tag).
#
# Needs: JDK 17+, rustup targets aarch64-linux-android and x86_64-linux-android, cargo-ndk,
# and an Android SDK ($ANDROID_HOME, default ~/Android/Sdk) with platforms/android-36,
# build-tools/36.0.0 and ndk/28.2.13676358. A release also needs cargo-about, which collects the
# licences of the Rust libraries (cargo install --locked cargo-about --features cli).
#
# Gradle itself and everything Gradle downloads go to $PARACHUTE_ANDROID_TOOLS
# (default android/.tools, ignored by git), never to ~/.gradle or ~/.android.
set -eu
VARIANT="${1:-debug}"
case "$VARIANT" in
  debug) TASK=assembleDebug ;;
  release) TASK=assembleRelease ;;
  test) TASK=testDebugUnitTest ;;
  *) echo "usage: android/build.sh [debug|release|test]" >&2; exit 2 ;;
esac
HERE="$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)"
ROOT="$(dirname "$HERE")"
T="${PARACHUTE_ANDROID_TOOLS:-$HERE/.tools}"
export ANDROID_HOME="${ANDROID_HOME:-$HOME/Android/Sdk}"
export ANDROID_NDK_HOME="${ANDROID_NDK_HOME:-$ANDROID_HOME/ndk/28.2.13676358}"
export GRADLE_USER_HOME="$T/gradle-home" ANDROID_USER_HOME="$T/android-home"
GRADLE_VERSION=9.9.4
GRADLE_SHA256=b2e9488498a2495d12f499d55c9a16fc48b1961ef051d384e13276e333de9f9b
APK="$HERE/app/build/outputs/apk/$VARIANT/app-$VARIANT.apk"

for need in "$ANDROID_HOME/platforms/android-36" "$ANDROID_HOME/build-tools/36.0.0" "$ANDROID_NDK_HOME"; do
  [ -d "$need" ] || { echo "android/build.sh: missing $need (install it with sdkmanager)" >&2; exit 1; }
done

mkdir -p "$T"
if [ ! -x "$T/gradle-$GRADLE_VERSION/bin/gradle" ]; then
  curl -sSfL -o "$T/gradle.zip" "https://services.gradle.org/distributions/gradle-$GRADLE_VERSION-bin.zip"
  echo "$GRADLE_SHA256  $T/gradle.zip" | sha256sum -c -
  unzip -q -o "$T/gradle.zip" -d "$T"
fi
echo "sdk.dir=$ANDROID_HOME" > "$HERE/local.properties"

if [ "$VARIANT" = test ]; then
  (cd "$HERE" && "$T/gradle-$GRADLE_VERSION/bin/gradle" --no-daemon -q "$TASK")
  echo "OK: Kotlin unit tests"
  exit
fi

# 1. Rust core (crates/parachute-android) -> app/src/main/jniLibs/<abi>/libparachute_android.so
(cd "$ROOT" && cargo ndk -t arm64-v8a -t x86_64 --platform 30 \
  -o "$HERE/app/src/main/jniLibs" build --release --locked -p parachute-android)

# 2. The licences of what is inside -> app/src/main/assets/licenses/ (Help > Open-source licences)
LICENSES="$HERE/app/src/main/assets/licenses"
rm -rf "$LICENSES"
mkdir -p "$LICENSES"
cp "$ROOT/LICENSE" "$ROOT/NOTICE" "$HERE/LICENSE-OpenPhoneUse" "$LICENSES/"
if cargo about --version >/dev/null 2>&1; then
  (cd "$ROOT" && cargo about generate --config about.toml --manifest-path crates/parachute-android/Cargo.toml \
    --target aarch64-linux-android --target x86_64-linux-android --locked --fail about.hbs) > "$LICENSES/THIRD-PARTY-LICENSES"
elif [ "$VARIANT" = release ]; then
  echo "android/build.sh: a release needs cargo-about, for the licences of the Rust libraries: cargo install --locked cargo-about --features cli" >&2
  exit 1
else
  echo "android/build.sh: no cargo-about, so this debug APK does not list the Rust libraries' licences" >&2
fi

# 3. Kotlin app + the .so files -> the APK
(cd "$HERE" && "$T/gradle-$GRADLE_VERSION/bin/gradle" --no-daemon -q "$TASK")

# 4. Checks: 16 KB alignment, signature, and that the licence texts are in the APK, whole
BT="$ANDROID_HOME/build-tools/36.0.0"
"$BT/zipalign" -c -P 16 4 "$APK"
"$BT/apksigner" verify "$APK"
for f in "$LICENSES"/*; do
  unzip -p "$APK" "assets/licenses/$(basename "$f")" | cmp -s - "$f" || {
    echo "android/build.sh: $APK does not carry $(basename "$f")" >&2; exit 1; }
done
echo "OK: $APK"
"$BT/aapt2" dump badging "$APK" | sed -n "s/^package: name='\([^']*\)' versionCode='\([^']*\)' versionName='\([^']*\)'.*/    \1 \3 (code \2)/p"
if [ "$VARIANT" = release ]; then
  if [ -n "${ANDROID_KEYSTORE_FILE:-}" ]; then
    echo "    signed with $ANDROID_KEYSTORE_FILE"
  else
    echo "    signed with the DEBUG key (ANDROID_KEYSTORE_FILE is not set): fine for testing, not for users"
  fi
fi
echo "Install:  adb install -r $APK"
