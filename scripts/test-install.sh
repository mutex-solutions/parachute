#!/bin/sh
# Tests install.sh against a local "release", in a throwaway home folder.
#   scripts/test-install.sh DIR    DIR holds parachute-<ver>-<arch>-linux.tar.gz (from package-linux.sh)
# It installs, installs again, checks that a changed tarball is refused, sets up
# key bindings in fake Omarchy and Hyprland configs, and uninstalls. It never
# uses sudo and touches nothing outside DIR.
set -eu
ROOT="$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)"
DIR="$(CDPATH='' cd -- "${1:?usage: test-install.sh DIR}" && pwd)"
WORK=$(mktemp -d "$DIR/.test-install.XXXXXX")
trap 'rm -rf "$WORK"' 0
fail() { echo "test-install: FAILED: $*" >&2; exit 1; }
pass() { echo "test-install: ok: $*"; }

mkdir "$WORK/release" "$WORK/home"
cp "$DIR"/parachute-*-linux.tar.gz "$WORK/release/"
(cd "$WORK/release" && sha256sum parachute-* > SHA256SUMS)

# A clean environment: the installer must not see this machine's desktop or config.
run() {
  env -i PATH="$PATH" HOME="$WORK/home" USER="${USER:-tester}" \
    OMARCHY_PATH="$WORK/no-omarchy" PARACHUTE_RELEASE_URL="file://$WORK/release" "$@"
}
install() { run sh "$ROOT/install.sh" --yes --no-packages --no-uinput "$@"; }
BIN=$WORK/home/.local/bin
ENV=$WORK/home/.config/parachute/env

# 1. A fresh install from the release folder.
install --no-bindings > "$WORK/log1" 2>&1 || { cat "$WORK/log1"; fail "install exited non-zero"; }
grep -q 'SHA256 verified' "$WORK/log1" || fail "no SHA256 verification in the output"
[ -x "$BIN/parachute" ] || fail "no binary"
run "$BIN/parachute" --version | grep -q "^parachute $("$ROOT/scripts/version.sh")\$" || fail "wrong version"
[ "$(stat -c %a "$ENV")" = 600 ] || fail "settings file is not 0600"
[ "$(stat -c %a "$BIN/parachute-listen")" = 700 ] || fail "wrapper is not 0700"
grep -q 'parachute doctor' "$WORK/log1" || fail "doctor did not run"
# The Settings window comes along when the tarball carries it.
if tar -tzf "$WORK"/release/parachute-*-linux.tar.gz | grep -q '/parachute-settings$'; then
  [ -x "$BIN/parachute-settings" ] || fail "the tarball has parachute-settings, the install does not"
  HAS_SETTINGS=1
else
  [ ! -e "$BIN/parachute-settings" ] || fail "parachute-settings came from nowhere"
  HAS_SETTINGS=0
fi
pass "fresh install (Settings window in the tarball: $HAS_SETTINGS)"

# The tarball carries the licence notices of the crates compiled into the binaries.
for f in "$WORK"/release/parachute-*-linux.tar.gz; do
  tar -xOzf "$f" --wildcards '*/THIRD-PARTY-LICENSES' > "$WORK/notices" 2>/dev/null || fail "no THIRD-PARTY-LICENSES in $(basename "$f")"
  for crate in rustls ureq zbus cosmic-text tiny-skia smithay-client-toolkit evdev; do
    grep -q "^  - $crate [0-9]" "$WORK/notices" || fail "THIRD-PARTY-LICENSES does not name $crate"
  done
  if tar -tzf "$f" | grep -q '/parachute-settings$'; then
    grep -q '^  - gtk4 [0-9]' "$WORK/notices" || fail "THIRD-PARTY-LICENSES does not name gtk4"
  fi
  grep -q 'Permission is hereby granted' "$WORK/notices" || fail "THIRD-PARTY-LICENSES has no licence texts"
done
pass "third-party notices in the tarball"

# 2. The settings file is read, and the environment wins over it.
printf 'PARACHUTE_API=openai\nPARACHUTE_API_KEY=from-file\nPARACHUTE_MODEL=file-model\nPARACHUTE_BASE_URL=http://127.0.0.1:9\n' >> "$ENV"
run "$BIN/parachute" doctor > "$WORK/doctor" 2>&1 || true
grep -q 'file-model, OpenAI API' "$WORK/doctor" || { cat "$WORK/doctor"; fail "doctor did not read the settings file"; }
run env PARACHUTE_MODEL=env-model "$BIN/parachute" doctor 2>&1 | grep -q 'env-model, OpenAI' || fail "the environment did not win"
grep -q 'from-file' "$WORK/doctor" && fail "doctor printed the key"
pass "settings file"

# 3. Installing again keeps the settings.
install --no-bindings > "$WORK/log2" 2>&1 || { cat "$WORK/log2"; fail "second install failed"; }
grep -q 'from-file' "$ENV" || fail "the second install overwrote the settings"
pass "reinstall keeps settings"

# 4. A tarball that does not match SHA256SUMS is refused, and nothing changes.
before=$(sha256sum < "$BIN/parachute")
for f in "$WORK"/release/parachute-*.tar.gz; do echo tampered >> "$f"; done
if install --no-bindings > "$WORK/log3" 2>&1; then fail "a changed tarball was installed"; fi
grep -q 'SHA256 mismatch' "$WORK/log3" || { cat "$WORK/log3"; fail "no mismatch message"; }
[ "$(sha256sum < "$BIN/parachute")" = "$before" ] || fail "the binary changed after a refused download"
cp "$DIR"/parachute-*-linux.tar.gz "$WORK/release/"
pass "changed download refused"

# 5. Omarchy (Lua) bindings: our own file plus one line in bindings.lua; a second run adds nothing.
mkdir -p "$WORK/omarchy/default/hypr" "$WORK/home/.config/hypr"
printf -- '-- my keys\n\no.bind("SUPER + X", "x", "true")\n\n' > "$WORK/home/.config/hypr/bindings.lua"
printf -- 'require("hypr.bindings")\n' > "$WORK/home/.config/hypr/hyprland.lua"
cp "$WORK/home/.config/hypr/bindings.lua" "$WORK/bindings.before"
omarchy() { run env OMARCHY_PATH="$WORK/omarchy" sh "$ROOT/install.sh" --yes --no-packages --no-uinput; }
omarchy > "$WORK/log4" 2>&1 || { cat "$WORK/log4"; fail "omarchy install failed"; }
omarchy > "$WORK/log5" 2>&1 || { cat "$WORK/log5"; fail "second omarchy install failed"; }
L=$WORK/home/.config/hypr/bindings.lua
[ "$(grep -c 'pcall(dofile, .*parachute.lua' "$L")" = 1 ] || { cat "$L"; fail "bindings.lua should load parachute.lua exactly once"; }
grep -q '^o.bind("SUPER + X", "x", "true")$' "$L" || fail "the user's own binding line was damaged"
grep -q 'o.bind("SUPER + ALT + P", "Parachute: open / close the assistant"' "$WORK/home/.config/hypr/parachute.lua" || fail "parachute.lua has no assistant key"
grep -q 'pcall(dofile' "$WORK/log4" || fail "the diff was not shown"
if command -v luac >/dev/null 2>&1; then luac -p "$L" "$WORK/home/.config/hypr/parachute.lua" || fail "Lua syntax"; fi
pass "Omarchy bindings"

# 6. Uninstall: binaries and our lines go, the user's lines and settings stay.
run env OMARCHY_PATH="$WORK/omarchy" sh "$ROOT/install.sh" --uninstall --yes > "$WORK/log6" 2>&1 || { cat "$WORK/log6"; fail "uninstall failed"; }
[ ! -e "$BIN/parachute" ] && [ ! -e "$BIN/parachute-listen" ] || fail "binaries left behind"
[ ! -e "$WORK/home/.config/hypr/parachute.lua" ] || fail "parachute.lua left behind"
grep -q 'parachute' "$L" && fail "bindings.lua still mentions parachute"
grep -q '^o.bind("SUPER + X", "x", "true")$' "$L" || fail "uninstall damaged the user's binding"
cmp -s "$WORK/bindings.before" "$L" || { diff "$WORK/bindings.before" "$L"; fail "bindings.lua is not byte-for-byte what it was"; }
[ ! -e "$L.bak.parachute" ] || fail "the backup file was left behind"
[ -f "$ENV" ] || fail "uninstall removed the settings without --purge"
[ ! -e "$BIN/parachute-settings" ] || fail "uninstall left parachute-settings behind"
pass "uninstall"

# 7. Plain Hyprland (hyprlang), then uninstall --purge.
rm -f "$L" "$WORK/home/.config/hypr/hyprland.lua"; printf 'bind = SUPER, X, exec, true\n' > "$WORK/home/.config/hypr/hyprland.conf"
install > "$WORK/log7" 2>&1 || { cat "$WORK/log7"; fail "hyprland install failed"; }
C=$WORK/home/.config/hypr/hyprland.conf
[ "$(grep -c '^source = .*/hypr/parachute.conf$' "$C")" = 1 ] || { cat "$C"; fail "hyprland.conf should source parachute.conf once"; }
# Again, with a config.toml that cannot be read: the keys that work must stay.
echo '[model' > "$WORK/home/.config/parachute/config.toml"
install > "$WORK/log7b" 2>&1 || { cat "$WORK/log7b"; fail "second hyprland install failed"; }
[ "$(grep -c '^source = .*/hypr/parachute.conf$' "$C")" = 1 ] || { cat "$C"; fail "a second install took the working keys out"; }
rm "$WORK/home/.config/parachute/config.toml"
grep -q '^bindd = SUPER ALT, P, Parachute: open / close the assistant, exec, .*parachute menu talk$' "$WORK/home/.config/hypr/parachute.conf" || { cat "$WORK/home/.config/hypr/parachute.conf"; fail "no assistant key"; }
run sh "$ROOT/install.sh" --uninstall --purge --yes > "$WORK/log8" 2>&1 || { cat "$WORK/log8"; fail "purge failed"; }
[ "$(cat "$C")" = 'bind = SUPER, X, exec, true' ] || { cat "$C"; fail "hyprland.conf was not restored"; }
[ ! -e "$WORK/home/.config/parachute" ] || fail "--purge left the settings"
pass "Hyprland bindings and purge"

# 8. Without --yes and without a terminal, nothing outside ~/.local and ~/.config/parachute changes.
printf 'bind = SUPER, X, exec, true\n' > "$C"
run setsid -w sh "$ROOT/install.sh" --no-packages --no-uinput < /dev/null > "$WORK/log9" 2>&1 || { cat "$WORK/log9"; fail "non-interactive install failed"; }
[ "$(cat "$C")" = 'bind = SUPER, X, exec, true' ] || fail "a config file was changed without asking"
grep -q 'there is no terminal to ask on' "$WORK/log9" || fail "no note about the skipped question"
pass "no change without consent"
# 9. The /dev/uinput setup, with a stand-in for sudo that only writes down what it is asked to run.
mkdir "$WORK/fakebin"
printf '#!/bin/sh\necho "$*" >> "%s"\n' "$WORK/sudo.log" > "$WORK/fakebin/sudo"
chmod +x "$WORK/fakebin/sudo"
run env PATH="$WORK/fakebin:$PATH" PARACHUTE_UINPUT_DEVICE="$WORK/no-such-device" \
  sh "$ROOT/install.sh" --yes --no-packages --no-bindings > "$WORK/log10" 2>&1 || { cat "$WORK/log10"; fail "uinput install failed"; }
for want in 'modprobe uinput' '/etc/modules-load.d/parachute.conf' '/etc/udev/rules.d/70-parachute-uinput.rules' \
  'udevadm control --reload-rules'; do
  grep -q -- "$want" "$WORK/sudo.log" || { cat "$WORK/sudo.log"; fail "the uinput setup did not run: $want"; }
done
# The group is only changed for a user who is not in it yet.
if id -nG "${USER:-tester}" 2>/dev/null | tr ' ' '\n' | grep -qx input; then
  grep -q -- 'usermod' "$WORK/sudo.log" && { cat "$WORK/sudo.log"; fail "usermod ran for a user who is in group input already"; }
  grep -q 'is in group input already' "$WORK/log10" || fail "no word that the user is in the group already"
else
  grep -q -- 'usermod -aG input' "$WORK/sudo.log" || { cat "$WORK/sudo.log"; fail "the uinput setup did not run: usermod -aG input"; }
fi
grep -q 'log out and in again' "$WORK/log10" || fail "no hint to log in again"
grep -q '^udev_rule=1$' "$WORK/home/.local/state/parachute/install.state" || fail "the udev rule was not remembered for uninstall"
run env PATH="$WORK/fakebin:$PATH" sh "$ROOT/install.sh" --no-packages --no-bindings < /dev/null > "$WORK/log11" 2>&1 || true
pass "uinput setup asks for the right root commands"

# 10. It says what group input really gives, before it asks.
warned() { # warned log: the warning is there, and comes before the question
  awk '/can read every keyboard/ { seen = 1 } /yes \(--yes\)$/ && /uinput now|to group/ { exit !seen } END { exit !seen }' "$1"
}
warned "$WORK/log10" || { cat "$WORK/log10"; fail "no word that group input can read every keyboard"; }
grep -q 'can read every keyboard' "$ROOT/packaging/aur/parachute-bin.install" || fail "the AUR package does not say it either"
pass "says that group input can read every keyboard"

# 11. A download that stops half-way (curl | sh) does nothing at all, wherever it stops.
size=$(wc -c < "$ROOT/install.sh")
start=$(grep -b '^main() {$' "$ROOT/install.sh" | cut -d: -f1)
[ -n "$start" ] || start=$size
end=$((size - $(tail -n 1 "$ROOT/install.sh" | wc -c))) # where the call of main starts
cut_at() { # cut_at shell bytes
  rm -rf "$WORK/cut"; mkdir "$WORK/cut"
  code=0
  head -c "$2" "$ROOT/install.sh" | run env HOME="$WORK/cut" "$1" -s -- --yes --no-packages --no-uinput --no-bindings \
    > "$WORK/log12" 2>&1 || code=$?
  [ -z "$(ls -A "$WORK/cut")" ] || { find "$WORK/cut" -type f; fail "$1: the first $2 of $size bytes installed something (exit $code)"; }
  # Before main() starts and right after its last brace the script is whole, and does nothing.
  [ "$2" -le $((start + 8)) ] || [ "$2" = "$end" ] || [ "$2" = $((end - 1)) ] || [ "$code" != 0 ] || fail "$1: the first $2 of $size bytes report success"
}
for shell in sh bash; do
  command -v "$shell" >/dev/null 2>&1 || continue
  n=500
  while [ "$n" -lt $((size - 40)) ]; do cut_at "$shell" "$n"; n=$((n + 997)); done
  n=$((size - 40))
  while [ "$n" -lt $((size - 1)) ]; do cut_at "$shell" "$n"; n=$((n + 1)); done
done
pass "a cut-off download does nothing"
echo "test-install: all passed"
