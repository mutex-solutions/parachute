#!/bin/sh
# The workspace version from Cargo.toml.
#   scripts/version.sh              prints it, e.g. 0.1.0
#   scripts/version.sh --check v0.1.0   fails unless the tag is "v" + that version
set -eu
ROOT="$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)"
version=$(awk '
  /^\[workspace\.package\]/ { inside = 1; next }
  /^\[/ { inside = 0 }
  inside && /^version[ \t]*=/ { gsub(/[^0-9A-Za-z.+-]/, "", $3); print $3; exit }
' "$ROOT/Cargo.toml")
[ -n "$version" ] || { echo "version.sh: no [workspace.package] version in Cargo.toml" >&2; exit 1; }
if [ "${1:-}" = --check ]; then
  tag=${2:?usage: version.sh --check vX.Y.Z}
  if [ "$tag" != "v$version" ]; then
    echo "version.sh: tag $tag does not match Cargo.toml version $version (expected v$version)." >&2
    echo "Set version = \"${tag#v}\" under [workspace.package], run cargo check, commit, and tag that commit." >&2
    exit 1
  fi
fi
echo "$version"
