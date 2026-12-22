#!/bin/sh
# Fails unless the commit is on origin/main, where changes need a reviewed pull
# request. A tag can be put on any commit, so the release workflow asks first.
#   scripts/check-release-commit.sh COMMIT     (needs the full history of main)
set -eu
COMMIT=${1:?usage: check-release-commit.sh COMMIT}
if git merge-base --is-ancestor "$COMMIT" refs/remotes/origin/main; then
  echo "$COMMIT is on main"
else
  echo "check-release-commit.sh: $COMMIT is not on main (or main was not fetched): refusing to release it" >&2
  exit 1
fi
