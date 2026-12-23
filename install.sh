#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
#
# Parachute installer for Omarchy and other Linux desktops.
#
#   curl -fsSL https://raw.githubusercontent.com/mutex-solutions/parachute/main/install.sh | sh
#
# It downloads the latest release for this computer, checks its SHA256, and puts
# `parachute` in ~/.local/bin. Then it sets up, asking before each change outside
# your home folder: the settings file, the `parachute-listen` wrapper, missing
# packages, access to /dev/uinput (for typing keys on Hyprland) and the voice
# key bindings on Omarchy or plain Hyprland.
#
# The download, SHA256 check and staged install follow DeskDive's scripts/install.sh
# (https://github.com/lymvista/DeskDive, MIT OR Apache-2.0); the "print each sudo
# command first, end with doctor" flow follows computer-use-linux's install.sh
# (MIT). See NOTICE.
#
# Options and environment variables: see usage() below, or run it with --help.
set -eu

REPO=${PARACHUTE_REPO:-https://github.com/mutex-solutions/parachute}
BIN_DIR=${PARACHUTE_INSTALL_DIR:-${XDG_BIN_HOME:-$HOME/.local/bin}}
CONFIG_DIR=${PARACHUTE_CONFIG_DIR:-${XDG_CONFIG_HOME:-$HOME/.config}/parachute} # as the program itself does
STATE_DIR=${XDG_STATE_HOME:-$HOME/.local/state}/parachute
CACHE_DIR=${XDG_CACHE_HOME:-$HOME/.cache}/parachute
HYPR_DIR=${XDG_CONFIG_HOME:-$HOME/.config}/hypr
STATE=$STATE_DIR/install.state
UDEV_RULE=/etc/udev/rules.d/70-parachute-uinput.rules
MODULES_LOAD=/etc/modules-load.d/parachute.conf
UINPUT=${PARACHUTE_UINPUT_DEVICE:-/dev/uinput} # another path only in tests
USER=${USER:-$(id -un)} # not set in containers and cron
A11Y_FLAG=--force-renderer-accessibility

YES=0 VERSION=latest FROM_SOURCE=0 UNINSTALL=0 PURGE=0
DO_PACKAGES=1 DO_UINPUT=1 DO_BINDINGS=1

say() { printf '%s\n' "$*"; }
step() { printf '\n== %s\n' "$*"; }
ok() { printf '  ok: %s\n' "$*"; }
note() { printf '  note: %s\n' "$*"; }
warn() { printf '  warning: %s\n' "$*" >&2; }
fail() {
    printf 'parachute install: %s\n' "$*" >&2
    exit 1
}
have() { command -v "$1" >/dev/null 2>&1; }

# Kept in the script itself: with `curl | sh -s -- --help` there is no file to read it from.
usage() {
    cat <<'EOF'
Parachute installer for Omarchy and other Linux desktops.

  curl -fsSL https://raw.githubusercontent.com/mutex-solutions/parachute/main/install.sh | sh

Options (with the line above: ... | sh -s -- OPTIONS):
  --yes            answer yes to every question (for scripts)
  --version vX.Y.Z install that release instead of the latest
  --from-source    build with cargo instead of downloading (needs rust, ALSA headers)
  --uninstall      remove what this installer added (keeps your settings; see --purge)
  --purge          only with --uninstall: also remove your settings and keys
  --no-packages    do not offer to install missing packages
  --no-uinput      do not offer to set up /dev/uinput
  --no-bindings    do not offer to add key bindings and the bar item
  -h, --help       show this text

Environment:
  PARACHUTE_INSTALL_DIR  where the programs go (default ~/.local/bin)
  PARACHUTE_CONFIG_DIR   where the settings are (default ~/.config/parachute)
  PARACHUTE_RELEASE_URL  a folder URL that holds SHA256SUMS and the tarball
                         (default: the GitHub release); file:// works too
  PARACHUTE_REPO         the repository URL (default github.com/mutex-solutions/parachute)
EOF
}

# Everything from here on is one function, called on the last line: with `curl | sh`
# a download that stops half-way is then a syntax error, not half an install. The call
# is in braces, so that a cut inside that line runs nothing either.
main() {

while [ $# -gt 0 ]; do
    case "$1" in
        --yes | -y) YES=1 ;;
        --version)
            [ $# -ge 2 ] || fail '--version needs a value, for example --version v0.1.0'
            VERSION=$2
            shift
            ;;
        --version=*) VERSION=${1#--version=} ;;
        --from-source) FROM_SOURCE=1 ;;
        --uninstall) UNINSTALL=1 ;;
        --purge) PURGE=1 ;;
        --no-packages) DO_PACKAGES=0 ;;
        --no-uinput) DO_UINPUT=0 ;;
        --no-bindings) DO_BINDINGS=0 ;;
        -h | --help)
            usage
            exit 0
            ;;
        *) fail "unknown option $1 (try --help)" ;;
    esac
    shift
done
[ "$PURGE" = 0 ] || [ "$UNINSTALL" = 1 ] || fail '--purge only works together with --uninstall; nothing was changed'
case "$VERSION" in latest | v*) ;; *) VERSION=v$VERSION ;; esac

# The script runs from a pipe with `curl | sh`, so questions are asked on the terminal.
has_tty() { (: </dev/tty) 2>/dev/null; }

# ask "question": yes with --yes, the answer on a terminal, otherwise no.
ask() {
    if [ "$YES" = 1 ]; then
        say "  $1 yes (--yes)"
        return 0
    fi
    if ! has_tty; then
        note "skipped, there is no terminal to ask on: $1 (run again with --yes to do it)"
        return 1
    fi
    printf '  %s [y/N] ' "$1" >/dev/tty
    read -r reply </dev/tty || reply=
    case "$reply" in y | Y | yes | Yes | YES) return 0 ;; *) return 1 ;; esac
}

# Print a root command, then run it.
as_root() {
    if [ "$(id -u)" = 0 ]; then
        say "  + $*"
        "$@"
    else
        say "  + sudo $*"
        sudo "$@"
    fi
}

remember() { # remember key value: what this installer changed, for --uninstall
    mkdir -p "$STATE_DIR"
    is_remembered "$1" "$2" || printf '%s=%s\n' "$1" "$2" >>"$STATE"
}
is_remembered() { [ -f "$STATE" ] && grep -Fxq -- "$1=$2" "$STATE"; }
forget() { # forget key: it is undone
    [ -f "$STATE" ] || return 0
    sed -i "/^$1=/d" "$STATE"
}
remembered() { # remembered key: prints the last value, fails when unset
    [ -f "$STATE" ] || return 1
    value=$(sed -n "s/^$1=//p" "$STATE" | tail -n 1)
    [ -n "$value" ] && printf '%s\n' "$value"
}

is_omarchy() { have omarchy-version || [ -d "${OMARCHY_PATH:-/usr/share/omarchy}/default/hypr" ]; }
is_hyprland() { [ -n "${HYPRLAND_INSTANCE_SIGNATURE:-}" ] || have hyprctl || [ -d "$HYPR_DIR" ]; }
is_gnome() { case "${XDG_CURRENT_DESKTOP:-}" in *GNOME* | *gnome*) return 0 ;; *) return 1 ;; esac; }

distro() {
    id='' like=''
    if [ -r /etc/os-release ]; then
        id=$(sed -n 's/^ID=//p' /etc/os-release | tr -d '"')
        like=$(sed -n 's/^ID_LIKE=//p' /etc/os-release | tr -d '"')
    fi
    case " $id $like " in
        *" arch "*) echo arch ;;
        *" debian "* | *" ubuntu "*) echo debian ;;
        *" fedora "* | *" rhel "*) echo fedora ;;
        *) echo unknown ;;
    esac
}

# In every file this installer writes itself.
WRAPPER_MARK="Written by Parachute's install.sh"

# ---------------------------------------------------------------- uninstall

# The voice keys an installer before 0.2.0 added: its comment line and the line after it that
# loads our file. A line that only looks alike (your own include) is not touched.
remove_old_include() { # remove_old_include file
    file=$1
    [ -f "$file" ] && grep -q "Parachute voice keys (added by Parachute's install.sh" "$file" || return 0
    new=$(mktemp "$file.parachute.XXXXXX")
    # The blank line the installer put in front goes too.
    awk '
        ours && /hypr[.]parachute|hypr\/parachute[.]conf/ { ours = 0; next }
        { ours = 0 }
        /Parachute voice keys [(]added by Parachute.s install[.]sh/ { held = 0; ours = 1; next }
        held { print "" }
        { held = 0 }
        /^$/ { held = 1; next }
        { print }
        END { if (held) print "" }
    ' "$file" >"$new"
    say "  change to $file:"
    diff -u --label "$file" --label "$file (new)" "$file" "$new" | sed 's/^/    /' || true
    if ask "Remove these lines from $file?"; then
        cat "$new" >"$file"
        rm -f "$file.bak.parachute"
        ok "updated $file"
    else
        note "left $file as it is"
    fi
    rm -f "$new"
}

# Undo one root change. What was not undone stays on record, so that the next --uninstall
# can do it.
undo_root() { # undo_root key question command...
    key=$1
    shift
    if ask "$1"; then
        shift
        if as_root "$@"; then
            forget "$key"
            return 0
        fi
        warn "that failed: $*"
    fi
    LEFT="$LEFT $key"
    return 1
}

uninstall() {
    step 'Removing Parachute'
    LEFT=
    # It may be somewhere else than the default: the install wrote down where.
    if [ -z "${PARACHUTE_INSTALL_DIR:-}" ] && dir=$(remembered install_dir); then BIN_DIR=$dir; fi
    program=$BIN_DIR/parachute
    if [ -x "$program" ] && [ ! -d "$program" ] && "$program" setup --help >/dev/null 2>&1; then
        # Nothing of it may go on running without its files.
        "$program" menu quit </dev/null >/dev/null 2>&1 || true
        # What `parachute setup` put into the desktop config, while the command is still there.
        for what in bindings bar; do
            if out=$("$program" setup "$what" --remove --yes </dev/null 2>&1); then
                ok "took out: parachute setup $what"
            else
                warn "parachute setup $what --remove failed: $(printf '%s' "$out" | tail -n 1)"
                LEFT="$LEFT setup_$what"
            fi
        done
    fi
    # Only files this installer put there. One from before it kept a list has no record at all.
    listed=0
    if [ -f "$STATE" ] && grep -q '^file=' "$STATE"; then listed=1; fi
    for f in "$program" "$BIN_DIR/parachute-settings" "$BIN_DIR/parachute-listen"; do
        [ -e "$f" ] || continue
        case "$LEFT:$f" in
            *setup_*:"$program")
                note "kept $f: it is needed to take out the rest (then run --uninstall again)"
                continue
                ;;
        esac
        if [ -d "$f" ] || { [ "$listed" = 1 ] && ! is_remembered file "$f"; } ||
            { [ "$f" = "$BIN_DIR/parachute-listen" ] && ! grep -q "$WRAPPER_MARK" "$f"; }; then
            note "kept $f: this installer did not put it there"
            continue
        fi
        rm -f "$f"
        ok "removed $f"
    done
    remove_old_include "$HYPR_DIR/bindings.lua"
    remove_old_include "$HYPR_DIR/hyprland.conf"
    for f in "$HYPR_DIR/parachute.lua" "$HYPR_DIR/parachute.conf"; do
        if [ -e "$f" ] && grep -q "$WRAPPER_MARK" "$f" &&
            ! grep -q 'parachute' "$HYPR_DIR/bindings.lua" "$HYPR_DIR/hyprland.conf" "$HYPR_DIR/hyprland.lua" 2>/dev/null; then
            rm -f "$f"
            ok "removed $f"
        fi
    done
    if group=$(remembered uinput_group_added); then
        undo_root uinput_group_added "Take $USER out of group $group again (added for /dev/uinput)?" \
            gpasswd -d "$USER" "$group" || true
    fi
    if [ "$(remembered udev_rule || true)" = 1 ]; then
        if [ ! -e "$UDEV_RULE" ]; then
            forget udev_rule
        elif undo_root udev_rule "Remove the udev rule $UDEV_RULE?" rm -f "$UDEV_RULE"; then
            as_root udevadm control --reload-rules || true
            as_root udevadm trigger /dev/uinput || true
        fi
    fi
    if [ "$(remembered modules_load || true)" = 1 ]; then
        if [ ! -e "$MODULES_LOAD" ]; then
            forget modules_load
        else
            undo_root modules_load "Remove $MODULES_LOAD (loads the uinput module at boot)?" rm -f "$MODULES_LOAD" || true
        fi
    fi
    rm -rf "$CACHE_DIR"
    [ -n "$LEFT" ] || rm -f "$STATE"
    if [ "$PURGE" = 1 ]; then
        # The history of runs; older versions always wrote it to the second place.
        for dir in "$STATE_DIR" "$HOME/.local/state/parachute"; do
            [ -d "$dir" ] || continue
            find "$dir" -mindepth 1 -maxdepth 1 ! -path "$STATE" -exec rm -rf {} +
        done
        rmdir "$HOME/.local/state/parachute" 2>/dev/null || true
        if [ -n "${PARACHUTE_CONFIG_DIR:-}" ]; then
            # A folder of your choice may hold other things: only our files go.
            rm -f "$CONFIG_DIR/config.toml" "$CONFIG_DIR/secrets.toml" "$CONFIG_DIR/env" "$CONFIG_DIR"/env.migrated*
            rmdir "$CONFIG_DIR" 2>/dev/null || note "kept $CONFIG_DIR: it holds other files"
        else
            rm -rf "$CONFIG_DIR"
        fi
        ok "removed your settings and keys in $CONFIG_DIR"
    elif [ -d "$CONFIG_DIR" ]; then
        note "kept $CONFIG_DIR (your settings and keys); --uninstall --purge removes it"
    fi
    rmdir "$STATE_DIR" 2>/dev/null || true
    note 'tmux, at-spi2-core and alsa-lib were not removed: other programs use them'
    say
    if [ -n "$LEFT" ]; then
        say "Parachute is removed only in part. Not undone:$LEFT"
        say 'Run --uninstall again to finish; the record of it is kept.'
        return 1
    fi
    say 'Parachute is removed.'
}

if [ "$UNINSTALL" = 1 ]; then
    if uninstall; then exit 0; else exit 1; fi
fi

# ------------------------------------------------------------------ binary

[ "$(uname -s)" = Linux ] || fail "this installer is for Linux (found $(uname -s)). The Android app is an APK on the releases page: $REPO/releases"
case "$(uname -m)" in
    x86_64 | amd64) ARCH=x86_64 ;;
    arm64 | aarch64) ARCH=aarch64 ;;
    *) fail "no build for $(uname -m); try --from-source" ;;
esac

mkdir -p "$BIN_DIR" "$CACHE_DIR"
BIN_DIR=$(CDPATH='' cd "$BIN_DIR" && pwd)
for name in parachute parachute-settings parachute-listen; do
    [ ! -d "$BIN_DIR/$name" ] || fail "$BIN_DIR/$name is a directory; nothing was installed"
done
STAGE=$(mktemp -d "$CACHE_DIR/install.XXXXXXXX")
trap 'rm -rf "$STAGE"' 0
trap 'exit 1' HUP INT TERM

# The folder this script is in, when it runs from a file (not from a pipe).
SELF_DIR=
case "$0" in
    */install.sh) [ -f "$0" ] && SELF_DIR=$(CDPATH='' cd "$(dirname "$0")" && pwd) ;;
    install.sh) [ -f "$0" ] && SELF_DIR=$(pwd) ;;
esac

fetch() { # fetch url file
    if have curl; then
        curl -fsSL --retry 2 -o "$2" "$1"
    elif have wget; then
        wget -q -O "$2" "$1"
    else
        fail 'install curl or wget first'
    fi
}

sha256_of() {
    if have sha256sum; then
        sha256sum "$1" | cut -d' ' -f1
    elif have shasum; then
        shasum -a 256 "$1" | cut -d' ' -f1
    else
        fail 'install sha256sum (coreutils) to verify the download'
    fi
}

download_release() {
    if [ -n "${PARACHUTE_RELEASE_URL:-}" ]; then
        base=${PARACHUTE_RELEASE_URL%/}
    elif [ "$VERSION" = latest ]; then
        base=$REPO/releases/latest/download
    else
        base=$REPO/releases/download/$VERSION
    fi
    say "  from $base"
    fetch "$base/SHA256SUMS" "$STAGE/SHA256SUMS" ||
        fail "could not download SHA256SUMS from $base (no release yet, or no network). Try --from-source."
    # Exactly one tarball for this architecture, with a well-formed hash.
    want=
    [ "$VERSION" = latest ] || want=parachute-${VERSION#v}-$ARCH-linux.tar.gz
    line=$(awk -v arch="$ARCH" -v want="$want" '
        { sub(/\r$/, ""); name = $2; sub(/^\*/, "", name); sub(/^\.\//, "", name) }
        NF == 2 && (want == "" ? name ~ ("^parachute-[0-9A-Za-z.+-]+-" arch "-linux\\.tar\\.gz$") : name == want) { n++; hash = tolower($1); file = name }
        END { if (n != 1 || length(hash) != 64 || hash ~ /[^0-9a-f]/) exit 1; print hash, file }
    ' "$STAGE/SHA256SUMS") || fail "SHA256SUMS has no (single) entry for ${want:-$ARCH Linux}. Try --from-source."
    expected=${line%% *}
    asset=${line#* }
    fetch "$base/$asset" "$STAGE/$asset" || fail "could not download $asset"
    actual=$(sha256_of "$STAGE/$asset")
    [ "$actual" = "$expected" ] || fail "SHA256 mismatch for $asset (expected $expected, got $actual). Nothing was installed."
    ok "SHA256 verified: $asset"
    entry=$(tar -tzf "$STAGE/$asset" | awk -F/ '$NF == "parachute" { n++; file = $0 } END { if (n != 1) exit 1; print file }') ||
        fail "expected one parachute binary in $asset"
    tar -xOzf "$STAGE/$asset" "$entry" >"$STAGE/parachute"
    # The Settings window is a second binary; a release may or may not carry it.
    extra=$(tar -tzf "$STAGE/$asset" | awk -F/ '$NF == "parachute-settings" { print; exit }')
    if [ -n "$extra" ]; then
        tar -xOzf "$STAGE/$asset" "$extra" >"$STAGE/parachute-settings"
    fi
}

# The Settings window needs GTK 4.12 and libadwaita 1.5 or newer to build.
can_build_settings() {
    have pkg-config && pkg-config --atleast-version=4.12 gtk4 2>/dev/null &&
        pkg-config --atleast-version=1.5 libadwaita-1 2>/dev/null
}

build_from_source() {
    have cargo || fail 'building from source needs Rust: https://rustup.rs'
    if [ -n "$SELF_DIR" ] && [ -f "$SELF_DIR/Cargo.toml" ] && [ "$VERSION" = latest ]; then
        src=$SELF_DIR
        say "  building the checkout at $src"
    else
        have git || fail 'building from source needs git'
        src=$STAGE/src
        if [ "$VERSION" = latest ]; then
            git clone --quiet --depth 1 "$REPO" "$src"
        else
            git clone --quiet --depth 1 --branch "$VERSION" "$REPO" "$src"
        fi
    fi
    say '  cargo build --release (a few minutes; needs the ALSA headers: alsa-lib, or libasound2-dev on Debian/Ubuntu)'
    (cd "$src" && cargo build --release --locked -p parachute-agent) ||
        fail 'the build failed (see above)'
    target=${CARGO_TARGET_DIR:-target}
    # cargo ran in $src, so a relative folder is under it.
    case "$target" in /*) ;; *) target=$src/$target ;; esac
    cp "$target/release/parachute" "$STAGE/parachute"
    if can_build_settings; then
        say '  cargo build --release -p parachute-settings --features gui (the Settings window)'
        if (cd "$src" && cargo build --release --locked -p parachute-settings --features gui); then
            cp "$target/release/parachute-settings" "$STAGE/parachute-settings"
        else
            warn 'the Settings window did not build; everything else works without it'
        fi
    else
        say '  no Settings window: it needs the GTK 4.12 and libadwaita 1.5 development files'
    fi
}

step 'Getting parachute'
if [ "$FROM_SOURCE" = 1 ]; then
    build_from_source
elif [ -n "$SELF_DIR" ] && [ -x "$SELF_DIR/parachute" ] && [ -z "${PARACHUTE_RELEASE_URL:-}" ] && [ "$VERSION" = latest ]; then
    # Run from an unpacked release tarball: install the binary next to this script.
    say "  using $SELF_DIR/parachute"
    cp "$SELF_DIR/parachute" "$STAGE/parachute"
    if [ -x "$SELF_DIR/parachute-settings" ]; then
        cp "$SELF_DIR/parachute-settings" "$STAGE/parachute-settings"
    fi
else
    download_release
fi
[ -s "$STAGE/parachute" ] || fail 'the parachute binary is empty'
chmod 755 "$STAGE/parachute"
if ! shown=$("$STAGE/parachute" --version 2>&1); then
    fail "the binary does not run here: $shown
Release builds need glibc 2.39 or newer and libasound.so.2 (alsa-lib). Try: install.sh --from-source"
fi
mv -f "$STAGE/parachute" "$BIN_DIR/parachute"
ok "installed $BIN_DIR/parachute ($shown)"
WINDOW=$BIN_DIR/parachute-settings
if [ -s "$STAGE/parachute-settings" ]; then
    chmod 755 "$STAGE/parachute-settings"
    mv -f "$STAGE/parachute-settings" "$WINDOW"
    remember file "$WINDOW"
    ok "installed $WINDOW (the Settings window: parachute settings)"
else
    say '  no Settings window in this build; "parachute config" does the same from a terminal'
    if is_remembered file "$WINDOW"; then
        # `parachute settings` would start the old one, which does not fit this version.
        rm -f "$WINDOW"
        grep -Fxv -- "file=$WINDOW" "$STATE" >"$STAGE/state" || true
        cat "$STAGE/state" >"$STATE"
        ok 'removed the Settings window of the version before'
    elif [ -e "$WINDOW" ]; then
        note "$WINDOW is from somewhere else, or from an older install; it may not fit this version"
    fi
fi
forget install_dir
remember install_dir "$BIN_DIR"
remember file "$BIN_DIR/parachute"

# ---------------------------------------------------------------- settings

step 'Settings'
if [ ! -d "$CONFIG_DIR" ]; then
    mkdir -p "$CONFIG_DIR"
    chmod 700 "$CONFIG_DIR"
fi
ENV_FILE=$CONFIG_DIR/env
if [ -e "$ENV_FILE" ]; then
    ok "kept your $ENV_FILE"
    # It holds keys.
    if [ -n "$(find -L "$ENV_FILE" -perm /077)" ] && chmod 600 "$ENV_FILE"; then
        ok 'made it private (0600): others could read it'
    fi
else
    (
        umask 077
        cat >"$ENV_FILE" <<'EOF'
# Parachute settings. `parachute` reads this file at start; a variable that is
# already set in the environment wins. Plain NAME=value lines only.
# Keep this file private (it holds keys): chmod 600.
# Check it with: parachute doctor

# --- Model (required): any Anthropic Messages or OpenAI chat-completions endpoint.
#PARACHUTE_API=anthropic
#PARACHUTE_API_KEY=
#PARACHUTE_MODEL=
# A gateway or a local server instead of the provider's own URL:
#PARACHUTE_BASE_URL=
# The model for the final "is it done?" check (default: a fast one on the same endpoint):
#PARACHUTE_CHECK_MODEL=

# --- TypeSafe Jev as the first done-checker (optional).
#TYPESAFE_API_KEY=

# --- Voice for `parachute listen` (optional). Either a local OpenAI-compatible
# speech server, or ElevenLabs. All voice settings:
# https://mutex.solutions/docs/parachute/reference/configuration/
#SPEECH_BASE_URL=http://127.0.0.1:8000
#ELEVENLABS_API_KEY=
#PARACHUTE_MIC=
EOF
    )
    chmod 600 "$ENV_FILE"
    ok "created $ENV_FILE (private, 0600): or use: parachute settings"
fi

WRAPPER=$BIN_DIR/parachute-listen
# In single quotes for a shell script.
quoted() { printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")"; }
# `parachute` reads its settings by itself. A script that loaded the env file first would let
# that old file win over config.toml.
wrapper_text() {
    cat <<EOF
#!/bin/sh
# Starts \`parachute listen\`, for key bindings.
# $WRAPPER_MARK.
exec $(quoted "$BIN_DIR/parachute") listen "\$@"
EOF
}
if [ -e "$WRAPPER" ] && ! grep -q "$WRAPPER_MARK" "$WRAPPER"; then
    note "kept your own $WRAPPER"
else
    wrapper_text >"$WRAPPER"
    chmod 700 "$WRAPPER"
    remember file "$WRAPPER"
    ok "wrote $WRAPPER (key bindings call it)"
fi

case ":${PATH:-}:" in
    *":$BIN_DIR:"*) ;;
    *) warn "$BIN_DIR is not on your PATH. Add to your shell profile: export PATH=\"$BIN_DIR:\$PATH\"" ;;
esac

# ---------------------------------------------------------------- packages

has_atspi() {
    for f in /usr/lib/at-spi-bus-launcher /usr/libexec/at-spi-bus-launcher /usr/lib/at-spi2-core/at-spi-bus-launcher; do
        [ -x "$f" ] && return 0
    done
    return 1
}
has_alsa() {
    for f in /usr/lib/libasound.so.2 /usr/lib64/libasound.so.2 /usr/lib/*/libasound.so.2; do
        [ -e "$f" ] && return 0
    done
    return 1
}

step 'What Parachute needs to run'
missing=
if have tmux; then ok 'tmux (the agent runs shell commands in its own tmux session)'; else
    missing="$missing tmux"
    note 'tmux is missing: terminal tasks will not work'
fi
if has_atspi; then ok 'at-spi2-core (how Parachute reads and clicks in apps)'; else
    missing="$missing at-spi2-core"
    note 'at-spi2-core is missing: Parachute cannot read apps'
fi
if has_alsa; then ok 'alsa-lib (microphone and speaker)'; else
    missing="$missing alsa-lib"
    note 'alsa-lib (libasound.so.2) is missing: parachute will not start'
fi
if [ -n "$missing" ] && [ "$DO_PACKAGES" = 1 ]; then
    kind=$(distro)
    # shellcheck disable=SC2086 # $missing is a word list
    case "$kind" in
        arch)
            if have omarchy-pkg-add; then
                say "  Omarchy installs packages with: omarchy-pkg-add$missing (it runs sudo pacman)"
                if ask "Install$missing now?"; then
                    say "  + omarchy-pkg-add$missing"
                    omarchy-pkg-add $missing || warn 'package install failed'
                fi
            elif ask "Install$missing with pacman?"; then
                as_root pacman -S --needed --noconfirm $missing || warn 'package install failed'
            fi
            ;;
        debian)
            pkgs=$(printf '%s' "$missing" | sed 's/alsa-lib/libasound2/')
            if ask "Install$pkgs with apt?"; then
                as_root apt-get install -y $pkgs || warn 'package install failed'
            fi
            ;;
        fedora)
            if ask "Install$missing with dnf?"; then
                as_root dnf install -y $missing || warn 'package install failed'
            fi
            ;;
        *) note "install these with your package manager:$missing" ;;
    esac
elif [ -n "$missing" ]; then
    note "install these yourself:$missing"
fi

# Web pages are visible to Parachute only when the browser runs with the flag.
for pair in chromium:chromium-flags.conf google-chrome-stable:chrome-flags.conf; do
    browser=${pair%%:*} flags=${XDG_CONFIG_HOME:-$HOME/.config}/${pair#*:}
    if have "$browser"; then
        if [ -f "$flags" ] && grep -v '^[[:space:]]*#' "$flags" | grep -Eq -- "(^|[[:space:]])$A11Y_FLAG(=|[[:space:]]|\$)"; then
            ok "$browser starts with $A11Y_FLAG"
        else
            note "for web tasks, $browser must run with $A11Y_FLAG. Add that line to $flags and restart the browser."
        fi
    fi
done

# ------------------------------------------------------------------ uinput

uinput_group() { # the group that may write /dev/uinput, if it is not root's
    [ -e "$UINPUT" ] || return 1
    # shellcheck disable=SC2012,SC2046 # one known file; split ls's fields into $1..
    set -- $(ls -ln "$UINPUT")
    case "$1" in ?????w*) ;; *) return 1 ;; esac
    [ "$4" != 0 ] || return 1
    awk -F: -v gid="$4" '$3 == gid { print $1; found = 1 } END { exit !found }' /etc/group
}

# What membership of group input means; said before the question.
warn_input_group() {
    say '  Know this first: group input can read every keyboard and mouse, not only type. After this,'
    say '  any program running as you can type keys and can log all you type, passwords included.'
    say "  To take it back: sudo gpasswd -d $USER input (or this installer with --uninstall)."
}

UINPUT_FAILED=
uinput_step() { # a root command of this setup; a failure is said and counted
    as_root "$@" && return 0
    warn "that failed: $*"
    UINPUT_FAILED=1
    return 1
}
join_group() {
    uinput_step usermod -aG "$1" "$USER" || return 0
    remember uinput_group_added "$1"
}

step 'Keyboard (/dev/uinput)'
if [ -w "$UINPUT" ]; then
    ok 'you can write /dev/uinput: Parachute can type keys'
elif is_gnome && ! is_hyprland; then
    ok 'on GNOME, keys go through its remote desktop service: /dev/uinput is not needed'
elif [ "$DO_UINPUT" = 0 ]; then
    note "skipped (--no-uinput). Without /dev/uinput Parachute cannot press keys on Hyprland; parachute doctor shows the fix."
else
    say '  Parachute presses keys through a virtual keyboard (/dev/uinput). Hyprland has no'
    say '  other way to send keys to apps. Your user cannot write /dev/uinput yet.'
    if group=$(uinput_group); then
        if id -nG "$USER" | tr ' ' '\n' | grep -qx "$group"; then
            note "you are in group $group already, but this session started before that: log out and in again (or reboot)."
        else
            say "  Group $group may write it. This adds $USER to that group."
            [ "$group" != input ] || warn_input_group
            if ask "Add $USER to group $group (uses sudo)?"; then
                join_group "$group"
                [ -n "$UINPUT_FAILED" ] || note 'log out and in again (or reboot) for the group to take effect.'
            fi
        fi
    else
        say '  This needs root once. It will:'
        say "    1. load the uinput module now and at boot ($MODULES_LOAD)"
        say "    2. add a udev rule so group input may write /dev/uinput ($UDEV_RULE)"
        say "    3. add $USER to group input"
        warn_input_group
        if ask 'Set up /dev/uinput now (uses sudo)?'; then
            uinput_step modprobe uinput || true
            if [ ! -e "$MODULES_LOAD" ]; then
                printf 'uinput\n' >"$STAGE/modules"
                if uinput_step install -m 644 "$STAGE/modules" "$MODULES_LOAD"; then remember modules_load 1; fi
            fi
            printf '%s\n' '# Parachute: let group input use the virtual keyboard device.' \
                'KERNEL=="uinput", GROUP="input", MODE="0660", OPTIONS+="static_node=uinput"' >"$STAGE/rule"
            if uinput_step install -m 644 "$STAGE/rule" "$UDEV_RULE"; then remember udev_rule 1; fi
            uinput_step udevadm control --reload-rules || true
            as_root udevadm trigger /dev/uinput || true
            if id -nG "$USER" | tr ' ' '\n' | grep -qx input; then
                ok "$USER is in group input already"
            else
                join_group input
            fi
            [ -n "$UINPUT_FAILED" ] || note 'log out and in again (or reboot) for the group to take effect; then run: parachute doctor'
        fi
    fi
fi

# ---------------------------------------------------------------- bindings

# Write our own bindings file, then offer to add one line that loads it.
add_bindings() { # add_bindings ours user_file include_line reload_hint
    ours=$1 user_file=$2 include=$3
    if [ -e "$ours" ]; then
        ok "kept your $ours"
    else
        cat >"$ours"
        ok "wrote $ours"
    fi
    if grep -qF "$include" "$user_file"; then
        ok "$user_file already loads it"
        return 0
    fi
    new=$(mktemp "$user_file.parachute.XXXXXX")
    {
        cat "$user_file"
        # Start on a new line even when the file does not end with one.
        [ -z "$(tail -c 1 "$user_file")" ] || printf '\n'
        printf '\n%s\n%s\n' "$4" "$include"
    } >"$new"
    say "  To turn the keys on, one line is added to the end of $user_file:"
    diff -u --label "$user_file" --label "$user_file (new)" "$user_file" "$new" | sed 's/^/    /' || true
    if ask "Make this change to $user_file?"; then
        cp -p "$user_file" "$user_file.bak.parachute"
        cat "$new" >"$user_file"
        ok "updated $user_file (the old one is $user_file.bak.parachute)"
        remember bindings "$user_file"
    else
        note "not changed. To turn the keys on later, add this line to $user_file:  $include"
    fi
    rm -f "$new"
}

# `parachute setup` (0.2.0 and newer) writes the assistant's keys and the bar item, and
# takes them out again. Older releases only have the voice keys below.
has_setup() { "$BIN_DIR/parachute" setup status >/dev/null 2>&1; }

# setup_part what question: show what `parachute setup WHAT` would change, ask, do it.
# The command reads no answer itself here: stdin is the script when piped from curl.
setup_part() {
    what=$1 PART_DONE=0
    if ! plan=$("$BIN_DIR/parachute" setup "$what" --dry-run </dev/null 2>&1); then
        note "not set up: $(printf '%s' "$plan" | tail -n 1 | sed 's/\.$//'). Try later: parachute setup $what"
        return 0
    fi
    if ! printf '%s\n' "$plan" | grep -q '^+++ '; then
        ok "already set up (parachute setup $what)"
        PART_DONE=1
        return 0
    fi
    if [ "$what" = bindings ]; then
        printf '%s\n' "$plan" | grep -v 'dry run, nothing written' | sed 's/^/    /'
    else
        say '  Files that change (the full diff: parachute setup bar --dry-run):'
        printf '%s\n' "$plan" | sed -n 's/^+++ /    /p'
    fi
    if ask "$2"; then
        if "$BIN_DIR/parachute" setup "$what" --yes </dev/null >/dev/null 2>&1; then
            ok "done. Undo with: parachute setup $what --remove"
            remember "setup_$what" 1
            PART_DONE=1
        else
            warn "parachute setup $what failed; run it yourself to see why"
        fi
    else
        note "not changed. Later: parachute setup $what"
    fi
}

if [ "$DO_BINDINGS" = 0 ]; then
    step 'Key bindings and the bar item'
    note 'skipped (--no-bindings). Later: parachute setup bindings, parachute setup bar'
elif has_setup; then
    step 'Key bindings'
    say '  SUPER + ALT + P opens and closes the assistant (the pill at the top of the screen);'
    say '  SUPER + ALT + ESCAPE stops its work. Change them in Settings or with parachute config set keys.toggle.'
    setup_part bindings 'Add these key bindings?'
    if [ "$PART_DONE" = 1 ]; then
        # The voice keys of an older install load the same file a second time.
        remove_old_include "$HYPR_DIR/bindings.lua"
        remove_old_include "$HYPR_DIR/hyprland.conf"
    fi
    step 'Bar item'
    say "  Parachute's mark in the top bar shows what it is doing. Left click: Settings. Right click: menu."
    setup_part bar 'Add the bar item?'
else
    step 'Voice key bindings'
    KEYS='SUPER + ALT + P (hold to talk) and SUPER + SHIFT + ALT + P (toggle)'
    if [ "$DO_BINDINGS" = 0 ]; then
        note 'skipped (--no-bindings); https://mutex.solutions/docs/parachute/use/talk-on-omarchy/#key-bindings has the lines to add yourself'
    elif [ -f "$HYPR_DIR/bindings.lua" ] && is_omarchy; then
        say "  Omarchy: $KEYS."
        if [ ! -e "$HYPR_DIR/parachute.lua" ] && have hyprctl && hyprctl binds 2>/dev/null | grep -A6 'modmask: 72$' | grep -q 'key: P$'; then
            warn "SUPER + ALT + P is already bound here; edit $HYPR_DIR/parachute.lua to pick another key"
        fi
        add_bindings "$HYPR_DIR/parachute.lua" "$HYPR_DIR/bindings.lua" 'pcall(require, "hypr.parachute")' \
            "-- Parachute voice keys (added by Parachute's install.sh; the keys are in parachute.lua)" <<EOF
-- Parachute voice keys. Written by Parachute's install.sh; edit freely.
-- Loaded from bindings.lua with: pcall(require, "hypr.parachute")
local listen = "$WRAPPER"

-- Hold to talk to Parachute; let go to run what you said.
o.bind_hold("SUPER + ALT + P", "Talk to Parachute (hold)", listen .. " --once --hold",
  "Run what was said", listen .. " --stop")

-- Press once to talk; it stops by itself when you stop talking, or press again.
o.bind("SUPER + SHIFT + ALT + P", "Talk to Parachute (toggle)", listen .. " --once")
EOF
    elif [ -f "$HYPR_DIR/hyprland.conf" ]; then
        say "  Hyprland: $KEYS."
        add_bindings "$HYPR_DIR/parachute.conf" "$HYPR_DIR/hyprland.conf" "source = $HYPR_DIR/parachute.conf" \
            "# Parachute voice keys (added by Parachute's install.sh; the keys are in parachute.conf)" <<EOF
# Parachute voice keys. Written by Parachute's install.sh; edit freely.
# Hold to talk; \`bindr\` runs on release.
bind  = SUPER ALT, P, exec, $WRAPPER --once --hold
bindr = SUPER ALT, P, exec, $WRAPPER --stop
# Press once to talk; it stops by itself when you stop talking, or press again.
bind  = SUPER SHIFT ALT, P, exec, $WRAPPER --once
EOF
    else
        note 'no Hyprland config found; bind a key of your desktop to: parachute-listen --once'
    fi
fi

# ------------------------------------------------------------------ finish

step 'Checking the setup (parachute doctor)'
"$BIN_DIR/parachute" doctor || true

say
if [ -n "$UINPUT_FAILED" ]; then
    say 'Parachute is installed, but the /dev/uinput setup did not finish (see the warnings above):'
    say 'it cannot press keys on Hyprland yet. Run this installer again to retry.'
    exit 1
fi
say 'Parachute is installed. Next:'
say '  1. parachute settings   paste your model key, then press "Save and test"'
say "                          (or: parachute config set model.name ... ; the older $ENV_FILE works too)"
say '  2. parachute doctor     check the setup again'
say '  3. parachute demo       watch it act on this desktop, with no model'
say '  4. parachute run --ui "Open the Files app and go to the Downloads folder."'
say '  5. SUPER + ALT + P      open the assistant and say the task (uses your dictation tool, a speech server or ElevenLabs)'
say "Docs: https://mutex.solutions/docs/parachute/"
say "Remove it again with: curl -fsSL https://raw.githubusercontent.com/${REPO#https://github.com/}/main/install.sh | sh -s -- --uninstall"

}
{ main "$@"; }
