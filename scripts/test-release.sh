#!/bin/sh
# Tests the release path without releasing anything: which commits may be
# released, who gets the signing key, and what the published docs give away.
#   scripts/test-release.sh
set -eu
ROOT="$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)"
WORK=$(mktemp -d "${RUNNER_TEMP:-$ROOT}/.test-release.XXXXXX")
trap 'rm -rf "$WORK"' 0
FAILED=0
fail() { echo "test-release: FAILED: $*" >&2; FAILED=1; }
pass() { echo "test-release: ok: $*"; }
FLOW=$ROOT/.github/workflows/release.yml

# 1. Only a commit that is on main may be released.
g() { git -C "$WORK/clone" -c user.name=t -c user.email=t@example.invalid -c commit.gpgsign=false "$@"; }
git init -q --bare -b main "$WORK/origin.git"
git clone -q "$WORK/origin.git" "$WORK/clone" 2>/dev/null
g checkout -q -B main
g commit -q --allow-empty -m one
one=$(g rev-parse HEAD)
g commit -q --allow-empty -m two
g push -q origin main
g checkout -q -b unreviewed
g commit -q --allow-empty -m evil
check() { (cd "$WORK/clone" && sh "$ROOT/scripts/check-release-commit.sh" "$1") >"$WORK/out" 2>&1; }
if check "$(g rev-parse origin/main)" && check "$one"; then pass "commits on main may be released"
else fail "a commit on main was refused: $(cat "$WORK/out")"; fi
if check "$(g rev-parse HEAD)"; then fail "a commit that is not on main may be released"
elif grep -q 'is not on main' "$WORK/out"; then pass "a commit that is not on main is refused"
else fail "the check did not run: $(cat "$WORK/out")"; fi

# 2. The workflow runs that check in its first job, and every other job waits for it.
# job_of NAME: the lines of one job of release.yml.
job_of() { awk -v j="  $1:" '/^  [a-z_-]+:/ { on = ($0 == j) } on' "$FLOW"; }
# shellcheck disable=SC2016 # the text of the workflow, not a variable
if job_of meta | grep -q 'scripts/check-release-commit.sh "$GITHUB_SHA"'; then pass "release.yml checks the commit"
else fail "release.yml does not run check-release-commit.sh in the job meta"; fi
jobs=$(awk '/^jobs:/ { on = 1; next } on && /^  [a-z_-]+:/ { sub(/:.*/, ""); print $1 }' "$FLOW")
for job in $jobs; do
  [ "$job" = meta ] || job_of "$job" | grep -Eq '^    needs: .*meta' || fail "job $job does not wait for meta"
done

# 3. Signing secrets: only in the env of a step (10 spaces deep), only in a job behind the
# `release` environment, and that job runs nothing but GitHub's own actions.
awk '
  /^  [a-z_-]+:/ { job = $1; gated = 0 }
  /^    environment: release$/ { gated = 1 }
  /[$][{][{][^}]*secrets/ {
    n++; match($0, /^ */)
    if (RLENGTH < 10) { print "line " NR ": secret outside a step, every step of job " job " sees it"; bad = 1 }
    if (!gated) { print "line " NR ": secret in job " job " without environment: release"; bad = 1 }
    holds[job] = 1
  }
  /uses:/ { line = $0; sub(/.*uses: */, "", line); if (line !~ /^actions\//) other[job] = other[job] " " line }
  END {
    for (j in holds) if (j in other) { print "job " j " holds secrets and runs" other[j]; bad = 1 }
    if (!n) { print "no signing secrets found"; bad = 1 }
    exit bad
  }' "$FLOW" >"$WORK/secrets" || fail "signing secrets: $(cat "$WORK/secrets")"
[ -s "$WORK/secrets" ] || pass "only the signing step sees the signing secrets"
if job_of publish | grep -Eq '^    needs: .*sign'; then pass "publishing waits for the approved signing job"
else fail "publish does not wait for the job sign"; fi

# 4. Docs and scripts show example addresses, never one of a private network.
if (cd "$ROOT" && grep -rnE '(^|[^0-9.])(192\.168|10\.[0-9]+|172\.(1[6-9]|2[0-9]|3[01]))\.[0-9]+\.?[0-9]*' \
  README.md CONTRIBUTING.md SECURITY.md llms.txt install.sh docs scripts packaging --include='*.md' --include='*.txt' \
  --include='*.sh' --include='*.install' --include=parachute-listen) >"$WORK/hosts"; then
  fail "private network address in the docs: $(cat "$WORK/hosts")"
else pass "no private network address in the docs"; fi

[ "$FAILED" = 0 ] || exit 1
echo "test-release: all passed"
