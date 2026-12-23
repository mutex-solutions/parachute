#!/bin/sh
# Rewrite docs/reference/ from the code: the key tables of configuration.md, and all of
# cli.md and mcp-tools.md.
# Usage: scripts/gen-config-docs.sh [path/to/parachute]
# Without an argument it runs the binary with `cargo run`. The part between the
# "generated:begin" and "generated:end" lines is replaced by the output of
# `parachute config schema --markdown`; the rest of the file is kept.
# `cargo test` fails while one of the pages is stale.
set -eu
cd "$(dirname "$0")/.."
doc=docs/reference/configuration.md
schema=$(mktemp "${TMPDIR:-.}/schema.XXXXXX")
trap 'rm -f "$schema" "$doc.new"' EXIT
if [ $# -ge 1 ]; then
    "$1" config schema --markdown > "$schema"
else
    cargo run --quiet --locked -p parachute-agent --bin parachute -- config schema --markdown > "$schema"
fi
awk -v schema="$schema" '
    /^<!-- generated:begin/ { print; print ""; while ((getline line < schema) > 0) print line; skip = 1; next }
    /^<!-- generated:end/   { skip = 0 }
    !skip { print }
' "$doc" > "$doc.new"
mv "$doc.new" "$doc"
echo "wrote $doc"
PARACHUTE_WRITE_REFERENCE=1 cargo test --quiet --locked -p parachute-agent --bin parachute reference:: > /dev/null
echo "wrote docs/reference/cli.md and docs/reference/mcp-tools.md"
