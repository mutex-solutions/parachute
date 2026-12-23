#!/bin/sh
# Signs the release APK. The only step of the release that sees the Android key.
#   scripts/sign-apk.sh BUILT.apk VERSION OUTDIR
# Reads ANDROID_KEYSTORE_B64, ANDROID_KEYSTORE_PASSWORD, ANDROID_KEY_ALIAS and
# ANDROID_KEY_PASSWORD (docs/maintainers/releasing.md). Without the first one, the APK keeps the
# debug signature it was built with and is named so nobody takes it for the real one.
set -eu
[ $# = 3 ] || { echo "usage: sign-apk.sh BUILT.apk VERSION OUTDIR" >&2; exit 2; }
IN=$1 VERSION=$2 OUT=$3
BT=${ANDROID_HOME:?ANDROID_HOME is not set}/build-tools/36.0.0
mkdir -p "$OUT"
if [ -n "${ANDROID_KEYSTORE_B64:-}" ]; then
  APK=$OUT/parachute-$VERSION.apk
  KEYS=$(mktemp -d "${RUNNER_TEMP:-$OUT}/.sign.XXXXXX") # 0700
  trap 'rm -rf "$KEYS"' 0
  trap 'exit 1' HUP INT TERM
  printf '%s' "$ANDROID_KEYSTORE_B64" | base64 -d >"$KEYS/release.jks"
  "$BT/apksigner" sign --ks "$KEYS/release.jks" --ks-key-alias "$ANDROID_KEY_ALIAS" \
    --ks-pass env:ANDROID_KEYSTORE_PASSWORD --key-pass env:ANDROID_KEY_PASSWORD \
    --v4-signing-enabled false --out "$APK" "$IN"
else
  APK=$OUT/parachute-$VERSION-debug-signed.apk
  cp "$IN" "$APK"
  echo "::warning::No ANDROID_KEYSTORE_B64 secret: the APK is signed with a debug key. See docs/maintainers/releasing.md."
fi
"$BT/zipalign" -c -P 16 4 "$APK"
"$BT/apksigner" verify --print-certs "$APK" | grep -E 'DN|SHA-256'
"$BT/aapt2" dump badging "$APK" | grep -F "versionName='$VERSION'"
