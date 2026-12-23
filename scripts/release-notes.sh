#!/bin/sh
# Writes the notes of a GitHub release to stdout.
#   scripts/release-notes.sh v0.1.0 DIR   DIR holds the release files and SHA256SUMS
# Changes are the commit subjects since the tag before this one.
set -eu
TAG=${1:?usage: release-notes.sh vX.Y.Z DIR}
DIR=${2:?usage: release-notes.sh vX.Y.Z DIR}
REPO=${GITHUB_REPOSITORY:-mutex-solutions/parachute}
apk=
for f in "$DIR"/parachute-*.apk; do
  [ -e "$f" ] && apk=${f##*/} && break
done

cat <<NOTES
## Install

**Omarchy and other Linux** (x86_64 or arm64, glibc 2.39 or newer):

\`\`\`sh
curl -fsSL https://raw.githubusercontent.com/$REPO/main/install.sh | sh
\`\`\`

The installer checks the download against \`SHA256SUMS\`, puts \`parachute\` in \`~/.local/bin\`,
and asks before every change outside your home folder. Then run \`parachute doctor\` and \`parachute demo\`.
Docs: https://mutex.solutions/docs/parachute/

**Android** (11 or newer): download \`$apk\` below and open it on the phone,
or \`adb install -r $apk\`.
NOTES
case "$apk" in
  *debug-signed*)
    cat <<'NOTES'

> This APK is signed with a **debug key**, because the repository has no release
> keystore yet. It installs, but a later release signed with the real key will
> not update it: you will have to uninstall first.
NOTES
    ;;
esac

prev=$(git describe --tags --abbrev=0 "$TAG^" 2>/dev/null || true)
echo
echo "## Changes"
echo
if [ -n "$prev" ]; then
  git log --no-merges --pretty='- %s' "$prev..$TAG" 2>/dev/null || true
else
  echo "First release."
fi

cat <<NOTES

## Checksums (SHA256)

\`\`\`
$(cat "$DIR/SHA256SUMS")
\`\`\`
NOTES
