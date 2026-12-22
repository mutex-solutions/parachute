#!/bin/sh
# Sets pkgver and the checksums in packaging/aur/PKGBUILD from a release.
#   scripts/aur-update.sh 0.1.0 path/to/SHA256SUMS
# (SHA256SUMS is a file of the GitHub release.) Then copy packaging/aur/* into
# the AUR repository and run: makepkg --printsrcinfo > .SRCINFO
set -eu
ROOT="$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)"
VERSION=${1:?usage: aur-update.sh VERSION SHA256SUMS}
SUMS=${2:?usage: aur-update.sh VERSION SHA256SUMS}
VERSION=${VERSION#v}
P=$ROOT/packaging/aur
sum_of() { awk -v f="$1" '{ n = $2; sub(/^\*/, "", n) } n == f { print $1 }' "$SUMS"; }
local_sum() { sha256sum "$1" | cut -d' ' -f1; }
x86=$(sum_of "parachute-$VERSION-x86_64-linux.tar.gz")
arm=$(sum_of "parachute-$VERSION-aarch64-linux.tar.gz")
[ -n "$x86" ] || { echo "aur-update.sh: $SUMS has no parachute-$VERSION-x86_64-linux.tar.gz" >&2; exit 1; }
sed -i \
  -e "s/^pkgver=.*/pkgver=$VERSION/" \
  -e "s/^pkgrel=.*/pkgrel=1/" \
  -e "/^sha256sums=(/,/)/c\\sha256sums=('$(local_sum "$P/parachute-listen")'\\n            '$(local_sum "$P/70-parachute-uinput.rules")')" \
  -e "s/^sha256sums_x86_64=.*/sha256sums_x86_64=('$x86')/" \
  "$P/PKGBUILD"
if [ -n "$arm" ]; then
  sed -i -e "s/^arch=.*/arch=('x86_64' 'aarch64')/" -e "s/^sha256sums_aarch64=.*/sha256sums_aarch64=('$arm')/" "$P/PKGBUILD"
else
  # This release has no aarch64 tarball: package x86_64 only.
  sed -i -e "s/^arch=.*/arch=('x86_64')/" -e "s/^sha256sums_aarch64=.*/sha256sums_aarch64=('SKIP')/" "$P/PKGBUILD"
fi
echo "updated $P/PKGBUILD to $VERSION"
