#!/bin/sh
# Builds the Linux release tarball: dist/parachute-<version>-<arch>-linux.tar.gz
#
#   scripts/package-linux.sh                 cargo build --release, then package
#   scripts/package-linux.sh --binary PATH   package a binary that is already built
#   scripts/package-linux.sh --out DIR       write there instead of dist/
#
# The Settings window (parachute-settings) goes in too when it is there: built here
# when this machine has GTK 4.12 and libadwaita 1.5 or newer, or found beside --binary.
#
# The tarball unpacks to parachute-<version>-<arch>-linux/ with the binary,
# install.sh, LICENSE, NOTICE, THIRD-PARTY-LICENSES (the notices of the crates in the
# binaries, written by cargo-about), README.md and docs/omarchy.md. Used by
# .github/workflows/release.yml and for local test releases (docs/releasing.md).
set -eu
ROOT="$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)"
BINARY='' OUT="$ROOT/dist"
while [ $# -gt 0 ]; do
  case "$1" in
    --binary) BINARY=$2; shift ;;
    --out) OUT=$2; shift ;;
    *) echo "usage: scripts/package-linux.sh [--binary PATH] [--out DIR]" >&2; exit 2 ;;
  esac
  shift
done
case "$(uname -m)" in
  x86_64 | amd64) ARCH=x86_64 ;;
  arm64 | aarch64) ARCH=aarch64 ;;
  *) echo "package-linux.sh: unsupported architecture $(uname -m)" >&2; exit 1 ;;
esac
VERSION=$("$ROOT/scripts/version.sh")
cargo about --version >/dev/null 2>&1 || {
  echo "package-linux.sh: cargo-about is missing (it writes the licence notices): cargo install --locked cargo-about --features cli" >&2
  exit 1; }
if [ -z "$BINARY" ]; then
  (cd "$ROOT" && cargo build --release --locked -p parachute-agent)
  BINARY=${CARGO_TARGET_DIR:-$ROOT/target}/release/parachute
  if pkg-config --atleast-version=4.12 gtk4 2>/dev/null &&
    pkg-config --atleast-version=1.5 libadwaita-1 2>/dev/null; then
    (cd "$ROOT" && cargo build --release --locked -p parachute-settings --features gui)
  else
    rm -f "$(dirname "$BINARY")/parachute-settings"
    echo "package-linux.sh: no Settings window in this tarball (needs GTK 4.12 and libadwaita 1.5 to build)" >&2
  fi
fi
[ -x "$BINARY" ] || { echo "package-linux.sh: no binary at $BINARY" >&2; exit 1; }
built=$("$BINARY" --version)
[ "$built" = "parachute $VERSION" ] || {
  echo "package-linux.sh: the binary says '$built', Cargo.toml says $VERSION" >&2; exit 1; }

NAME=parachute-$VERSION-$ARCH-linux
mkdir -p "$OUT"
STAGE=$(mktemp -d "$OUT/.package.XXXXXX")
trap 'rm -rf "$STAGE"' 0
mkdir -p "$STAGE/$NAME/docs"
cp "$BINARY" "$STAGE/$NAME/parachute"
strip "$STAGE/$NAME/parachute" 2>/dev/null || true
chmod 755 "$STAGE/$NAME/parachute"
SETTINGS=$(dirname "$BINARY")/parachute-settings
if [ -x "$SETTINGS" ]; then
  cp "$SETTINGS" "$STAGE/$NAME/parachute-settings"
  strip "$STAGE/$NAME/parachute-settings" 2>/dev/null || true
  chmod 755 "$STAGE/$NAME/parachute-settings"
fi
cp "$ROOT/install.sh" "$ROOT/LICENSE" "$ROOT/NOTICE" "$ROOT/README.md" "$STAGE/$NAME/"
cp "$ROOT/docs/omarchy.md" "$STAGE/$NAME/docs/"
# The notices of the crates compiled in. The Settings window has its own set (GTK).
notices() { # notices crate [cargo-about options]
  manifest=$ROOT/crates/$1/Cargo.toml
  shift
  cargo about generate --config "$ROOT/about.toml" --manifest-path "$manifest" --target "$ARCH-unknown-linux-gnu" \
    --frozen --fail "$@" "$ROOT/about.hbs"
}
(cd "$ROOT" && cargo fetch --locked)
notices parachute > "$STAGE/notices" &
if [ -x "$SETTINGS" ]; then notices parachute-settings --features gui > "$STAGE/notices-settings"; fi
wait $!
{
  echo "Parachute contains the Rust standard library (MIT OR Apache-2.0, https://www.rust-lang.org) and the"
  echo "open-source crates below. Parachute's own licence is in LICENSE, see also NOTICE."
  printf '\n######## parachute ########\n'
  cat "$STAGE/notices"
  if [ -x "$SETTINGS" ]; then
    printf '\n######## parachute-settings ########\n'
    cat "$STAGE/notices-settings"
  fi
} > "$STAGE/$NAME/THIRD-PARTY-LICENSES"
chmod 755 "$STAGE/$NAME/install.sh"
# Stable order, owner and dates, so the same source gives the same tarball.
tar --sort=name --owner=0 --group=0 --numeric-owner --mtime='2026-01-01 00:00:00Z' \
  -C "$STAGE" -cf - "$NAME" | gzip -n -9 > "$OUT/$NAME.tar.gz"
echo "$OUT/$NAME.tar.gz"
