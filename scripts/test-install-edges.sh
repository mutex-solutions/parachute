#!/bin/sh
# Tests the parts of install.sh around the program itself: what an uninstall may touch, what
# stays on record, version pins, odd paths. The "releases" hold stand-in scripts, so nothing
# is built and it takes seconds.
#   scripts/test-install-edges.sh [install.sh]   (another copy, to see an old one fail)
# It uses no sudo and writes only below target/.
# shellcheck disable=SC2016,SC2119,SC2120 # $ in stand-in scripts; optional arguments
set -eu
ROOT="$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)"
INSTALLER=${1:-$ROOT/install.sh}
mkdir -p "$ROOT/target"
WORK=$(mktemp -d "$ROOT/target/test-edges.XXXXXX")
trap 'rm -rf "$WORK"' 0
FAILED=0
ARCH=$(uname -m)
[ "$ARCH" != arm64 ] || ARCH=aarch64

# A stand-in for the program: it knows its version and writes down how it is called.
# `setup X --remove` fails while ~/setup-fails exists.
stub() { # stub version file
  cat > "$2" <<EOF
#!/bin/sh
echo "\$*" >> "\$HOME/calls"
case "\$1 \$*" in
  --version*) echo "parachute $1" ;;
  setup*--remove*) [ ! -e "\$HOME/setup-fails" ] || { echo "cannot take it out" >&2; exit 1; } ;;
  listen*) echo "model=\${PARACHUTE_MODEL:-unset} args=\$*" ;;
esac
EOF
  chmod +x "$2"
}
release() { # release dir version [with-settings]
  mkdir -p "$1" "$WORK/pack/p"
  stub "$2" "$WORK/pack/p/parachute"
  rm -f "$WORK/pack/p/parachute-settings"
  [ $# -lt 3 ] || stub "$2" "$WORK/pack/p/parachute-settings"
  tar -czf "$1/parachute-$2-$ARCH-linux.tar.gz" -C "$WORK/pack" p
  (cd "$1" && sha256sum parachute-*.tar.gz > SHA256SUMS)
}
release "$WORK/cli" 9.0.0
release "$WORK/gui" 9.0.0 with-settings
release "$WORK/rc" 9.0.0-rc1

mkdir "$WORK/sudo-ok" "$WORK/sudo-bad"
printf '#!/bin/sh\necho "$*" >> "$HOME/sudo.log"\n' > "$WORK/sudo-ok/sudo"
printf '#!/bin/sh\necho "$*" >> "$HOME/sudo.log"\nexit 1\n' > "$WORK/sudo-bad/sudo"
chmod +x "$WORK"/sudo-*/sudo

# Each case has its own home. The machine's desktop and settings are out of sight.
new_home() { H=$WORK/$1; mkdir -p "$H"; BIN=$H/.local/bin; STATE=$H/.local/state/parachute/install.state; REL=$WORK/cli; }
run() { env -i PATH="$PATH" HOME="$H" USER=tester OMARCHY_PATH="$H/none" PARACHUTE_RELEASE_URL="file://$REL" "$@"; }
quiet() { run setsid -w "$@" < /dev/null > "$H/log" 2>&1; } # no terminal: every question is a no
OPTS='--yes --no-packages --no-uinput --no-bindings'
# shellcheck disable=SC2086 # a word list
install() { quiet sh "$INSTALLER" $OPTS "$@"; }
uninstall() { quiet sh "$INSTALLER" --uninstall --yes "$@"; }
check() { # check "what" command...
  what=$1; shift
  if "$@"; then echo "ok: $what"; else echo "FAILED: $what"; sed 's/^/    | /' "$H/log" | tail -n 8; FAILED=$((FAILED + 1)); fi
}
not() { ! "$@"; }
says() { grep -qF -- "$1" "$H/log"; }

new_home help
sh -s -- --help < "$INSTALLER" > "$H/log" 2>&1 || true
check 'help works from a pipe and names every variable' says PARACHUTE_REPO

new_home purge-alone
check '--purge without --uninstall is refused' not install --purge
check '... and installs nothing' [ ! -e "$BIN/parachute" ]

new_home no-user
check 'it runs without USER' quiet env -u USER PARACHUTE_UINPUT_DEVICE="$H/none" sh "$INSTALLER" --no-packages --no-bindings

new_home own-files
mkdir -p "$BIN"
echo mine > "$BIN/parachute-listen"; echo mine > "$BIN/parachute-settings"
install || true; uninstall || true
check 'your own parachute-listen and parachute-settings survive an uninstall' \
  [ "$(cat "$BIN/parachute-listen" "$BIN/parachute-settings" 2>/dev/null)" = "mine
mine" ]
check 'the program itself is removed' [ ! -e "$BIN/parachute" ]

new_home elsewhere
quiet env PARACHUTE_INSTALL_DIR="$H/opt it's" sh "$INSTALLER" --yes --no-packages --no-uinput --no-bindings || true
check 'the wrapper works in a folder with a space and a quote' [ "$(run "$H/opt it's/parachute-listen" --once)" = 'model=unset args=listen --once' ]
uninstall || true
check 'an uninstall finds another install folder by itself' [ ! -e "$H/opt it's/parachute" ]

new_home wrapper
mkdir -p "$H/.config/parachute"
printf 'PARACHUTE_MODEL=old\n' > "$H/.config/parachute/env"
chmod 644 "$H/.config/parachute/env"
install || true
check 'the wrapper leaves reading the settings to the program' [ "$(run "$BIN/parachute-listen")" = 'model=unset args=listen' ]
check 'a settings file others can read is made private' [ "$(stat -c %a "$H/.config/parachute/env")" = 600 ]

new_home own-include
mkdir -p "$H/.config/hypr"
printf 'source = ~/.config/hypr/parachute.conf.local\nsource = ~/.config/hypr/parachute.conf\n# personal\n' > "$H/.config/hypr/hyprland.conf"
echo '# mine' > "$H/.config/hypr/parachute.conf"
cp "$H/.config/hypr/hyprland.conf" "$H/before"
install || true; uninstall || true
check 'includes that are not ours stay' cmp -s "$H/before" "$H/.config/hypr/hyprland.conf"
check '... and so does the file they load' [ -e "$H/.config/hypr/parachute.conf" ]

new_home old-include
mkdir -p "$H/.config/hypr"
printf 'bind = SUPER, X, exec, true\n' > "$H/before"
{ cat "$H/before"; printf '\n%s\n%s\n' "# Parachute voice keys (added by Parachute's install.sh; the keys are in parachute.conf)" "source = $H/.config/hypr/parachute.conf"; } > "$H/.config/hypr/hyprland.conf"
echo "# Parachute voice keys. Written by Parachute's install.sh; edit freely." > "$H/.config/hypr/parachute.conf"
install || true; uninstall || true
check "an older installer's lines are taken out" cmp -s "$H/before" "$H/.config/hypr/hyprland.conf"
check '... with the file they load' [ ! -e "$H/.config/hypr/parachute.conf" ]

new_home receipts
install || true
mkdir -p "$(dirname "$STATE")"
echo uinput_group_added=input >> "$STATE"
quiet env PATH="$WORK/sudo-ok:$PATH" sh "$INSTALLER" --uninstall || true
check 'a skipped group change stays on record' grep -q uinput_group_added "$STATE"
quiet env PATH="$WORK/sudo-bad:$PATH" sh "$INSTALLER" --uninstall --yes || true
check 'a failed group change stays on record' grep -q uinput_group_added "$STATE"
check 'the next uninstall does it' quiet env PATH="$WORK/sudo-ok:$PATH" sh "$INSTALLER" --uninstall --yes
check '... and then forgets it' [ ! -e "$STATE" ]
check 'it asked root twice' [ "$(grep -c gpasswd "$H/sudo.log")" = 2 ]

new_home pinned
REL=$WORK/rc
check 'a pinned version does not take its release candidate' not install --version v9.0.0
check 'the release candidate itself can be pinned' install --version v9.0.0-rc1

new_home gui
REL=$WORK/gui; install || true
[ -x "$BIN/parachute-settings" ] || { echo "FAILED: no Settings window installed"; FAILED=$((FAILED + 1)); }
REL=$WORK/cli; install || true
check 'an old Settings window does not outlive its version' [ ! -e "$BIN/parachute-settings" ]

new_home folder
mkdir -p "$BIN/parachute-settings"
REL=$WORK/gui
check 'a folder in the way is refused' not install
check '... before anything is installed' [ ! -e "$BIN/parachute" ]

new_home target-dir
mkdir -p "$H/src" "$H/fake"
cp "$INSTALLER" "$H/src/install.sh"; : > "$H/src/Cargo.toml"
stub 9.0.0 "$H/built"
printf '#!/bin/sh\nmkdir -p out/release && cp "$HOME/built" out/release/parachute\n' > "$H/fake/cargo"
printf '#!/bin/sh\nexit 1\n' > "$H/fake/pkg-config"
chmod +x "$H"/fake/*
(cd "$H" && quiet env PATH="$H/fake:$PATH" CARGO_TARGET_DIR=out sh src/install.sh --from-source --yes --no-packages --no-uinput --no-bindings) || true
check 'a relative CARGO_TARGET_DIR works' [ -x "$BIN/parachute" ]

new_home uinput
quiet env PATH="$WORK/sudo-bad:$PATH" PARACHUTE_UINPUT_DEVICE="$H/none" sh "$INSTALLER" --yes --no-packages --no-bindings && code=0 || code=$?
check 'a failed uinput setup is not a success' [ "$code" != 0 ]
check '... and does not send you to log in again' not says 'log out and in again'

new_home profile
install || true
quiet env PARACHUTE_CONFIG_DIR="$H/b" sh "$INSTALLER" --yes --no-packages --no-uinput --no-bindings || true
mkdir -p "$H/b"; touch "$H/b/config.toml" "$H/b/secrets.toml" "$H/b/holiday.jpg"
quiet env PARACHUTE_CONFIG_DIR="$H/b" sh "$INSTALLER" --uninstall --purge --yes || true
check 'purge removes the settings the program uses' [ ! -e "$H/b/secrets.toml" ]
check '... nothing else in that folder' [ -e "$H/b/holiday.jpg" ]
check '... and not another profile' [ -e "$H/.config/parachute/env" ]

new_home history
mkdir -p "$H/.local/state/parachute"; echo '{}' > "$H/.local/state/parachute/runs.jsonl"
quiet env XDG_STATE_HOME="$H/state" sh "$INSTALLER" --yes --no-packages --no-uinput --no-bindings || true
mkdir -p "$H/state/parachute"; echo '{}' > "$H/state/parachute/runs.jsonl"
quiet env XDG_STATE_HOME="$H/state" sh "$INSTALLER" --uninstall --purge --yes || true
check 'purge removes the history of runs' [ ! -e "$H/state/parachute" ]
check '... also from its old place' [ ! -e "$H/.local/state/parachute" ]

new_home setup-fails
install || true
touch "$H/setup-fails"
check 'an uninstall that could not finish says so' not uninstall
check '... and keeps the program that can finish it' [ -x "$BIN/parachute" ]
check 'the assistant is told to quit first' grep -q '^menu quit$' "$H/calls"
rm "$H/setup-fails"
check 'the second try finishes' uninstall
check '... completely' [ ! -e "$BIN/parachute" ]

new_home browser
mkdir -p "$H/.config" "$H/fake"
printf '#!/bin/sh\n' > "$H/fake/chromium"; chmod +x "$H/fake/chromium"
echo '# --force-renderer-accessibility' > "$H/.config/chromium-flags.conf"
# shellcheck disable=SC2086
quiet env PATH="$H/fake:$PATH" sh "$INSTALLER" $OPTS || true
check 'a commented browser flag does not count' says 'chromium must run with'

if [ "$FAILED" != 0 ]; then echo "test-install-edges: $FAILED FAILED"; exit 1; fi
echo 'test-install-edges: all passed'
