#!/usr/bin/env bash
# shellcheck disable=SC1090,SC2034  # task files are sourced by name; CHROMIUM is used by the sourced omarchy tasks
# parachute eval: run a set of everyday tasks and check each one independently.
#
# The agent's own "done" is NOT trusted here. After every task a check reads the real
# state (a setting, a file, a database row, a window title) and decides pass or fail.
#
# Usage:
#   scripts/eval.sh android [--serial emulator-5554] [--model M] [--only ID[,ID]] [--out DIR]
#   scripts/eval.sh omarchy [--model M] [--only ID[,ID]] [--out DIR]
#   scripts/eval.sh list android|omarchy
#   scripts/eval.sh report DIR [DIR...]        # one table from several runs
#
# Environment:
#   PARACHUTE        the binary (default: target/release/parachute, else `parachute` on PATH)
#   ADB              adb (default: adb on PATH)
#   EVAL_HOME        omarchy: a scratch HOME that is WIPED before every task
#                    (default: $XDG_STATE_HOME/parachute-eval/home). Apps are started with this
#                    HOME, so your own files and browser profile are never touched.
#   EVAL_WORKSPACE   omarchy: Hyprland workspace to run on (default: the current one)
#   EVAL_MAX_TURNS   planner turns per task (default 12);  EVAL_TIMEOUT seconds (default 300)
#   EVAL_RECORD=1    record a video of every task into the out dir (screenrecord / gpu-screen-recorder)
#
# Results: DIR/results.tsv (one line per task), DIR/<id>.json (the outcome), DIR/<id>.log
# (what the planner saw and did), and a table on stdout. Exit code 0 only if every task passed.
#
# The tasks live in scripts/eval/android.tasks and scripts/eval/omarchy.tasks.
set -u
ROOT=$(cd "$(dirname "$0")/.." && pwd)
TASKS_DIR=$ROOT/scripts/eval
die() { echo "eval: $*" >&2; exit 2; }

# ---- task registry -------------------------------------------------------------------------
IDS=(); declare -A APP TEXT SETUP CHECK
# task ID APP "what the user says" 'setup snippet' 'check snippet (exit 0 = pass)'
# A setup that ends with `needs "reason"` skips the task: it is not counted.
needs() { echo "skipped: $*"; exit 77; }
task() { IDS+=("$1"); APP[$1]=$2; TEXT[$1]=$3; SETUP[$1]=$4; CHECK[$1]=$5; }

report() {
  [ $# -gt 0 ] || die "report needs at least one result dir"
  cat "${@/%//results.tsv}" 2>/dev/null | awk -F'\t' '
    { key=$1"\t"$2"\t"$3; if(!(key in seen)){seen[key]=1; order[++n]=key}
      col[$4]=1; cell[key,$4]=$5 (($5=="pass")?"":" ("$7")") ; if($5=="pass")pass[$4]++; if($5!="skip")tot[$4]++ }
    END { m=asorti(col,cs); printf "| platform | task | app |"; for(i=1;i<=m;i++)printf " %s |",cs[i]; print "";
      printf "|---|---|---|"; for(i=1;i<=m;i++)printf "---|"; print "";
      for(j=1;j<=n;j++){split(order[j],k,"\t"); printf "| %s | %s | %s |",k[1],k[2],k[3];
        for(i=1;i<=m;i++)printf " %s |",((order[j],cs[i]) in cell)?cell[order[j],cs[i]]:"-"; print ""}
      printf "| | **passed** | |"; for(i=1;i<=m;i++)printf " **%d/%d** |",pass[cs[i]],tot[cs[i]]; print "" }'
}

cmd=${1:-}; shift || true
case "$cmd" in
  report) report "$@"; exit 0 ;;
  list) . "$TASKS_DIR/${1:?android or omarchy}.tasks"; for i in "${IDS[@]}"; do printf '%-18s %-10s %s\n' "$i" "${APP[$i]}" "${TEXT[$i]}"; done; exit 0 ;;
  android|omarchy) platform=$cmd ;;
  *) sed -n '2,24p' "$0" | sed 's/^# \{0,1\}//'; exit 2 ;;
esac

serial=""; model=${PARACHUTE_MODEL:-}; only=""; out=""; label=""
while [ $# -gt 0 ]; do case "$1" in
  --serial) serial=$2; shift 2 ;; --model) model=$2; shift 2 ;; --only) only=$2; shift 2 ;;
  --out) out=$2; shift 2 ;; --label) label=$2; shift 2 ;; *) die "unknown option $1" ;; esac; done
[ -n "$model" ] || die "no model: pass --model or set PARACHUTE_MODEL"
export PARACHUTE_MODEL=$model
label=${label:-$model}
P=${PARACHUTE:-}; [ -n "$P" ] || { [ -x "$ROOT/target/release/parachute" ] && P=$ROOT/target/release/parachute || P=parachute; }
out=${out:-$ROOT/target/eval/$(date +%Y%m%d-%H%M)-$platform-$model}; mkdir -p "$out"
MAX_TURNS=${EVAL_MAX_TURNS:-12}; TIMEOUT=${EVAL_TIMEOUT:-300}

# ---- platform glue --------------------------------------------------------------------------
if [ "$platform" = android ]; then
  ADB=${ADB:-adb}
  [ -n "$serial" ] || serial=$($ADB devices | awk 'NR>1 && $2=="device"{print $1; exit}')
  [ -n "$serial" ] || die "no Android device; start an emulator or pass --serial"
  a() { "$ADB" -s "$serial" "$@"; }
  sh_() { a shell "$@" </dev/null | tr -d '\r'; }
  root_() { sh_ "su 0 sh -c '$*'" 2>/dev/null; }   # emulators and userdebug builds only
  run_agent() { timeout "$TIMEOUT" "$P" --platform android --serial "$serial" run --yes --json --verbose --max-turns "$MAX_TURNS" "$1"; }
  before_task() { sh_ input keyevent KEYCODE_WAKEUP; sh_ input keyevent KEYCODE_HOME; sleep 1; }
  after_task() { :; }
  rec_start() { a shell screenrecord --bit-rate 4000000 --time-limit 180 /sdcard/eval.mp4 </dev/null & REC=$!; sleep 1; }
  rec_stop() { sleep 1; sh_ pkill -INT screenrecord; wait "$REC" 2>/dev/null; sleep 1; a pull /sdcard/eval.mp4 "$1" >/dev/null 2>&1; sh_ rm -f /sdcard/eval.mp4; }
else
  command -v hyprctl >/dev/null || die "omarchy tasks need Hyprland (hyprctl not found)"
  H=${EVAL_HOME:-${XDG_STATE_HOME:-$HOME/.local/state}/parachute-eval/home}
  case "$H" in "$HOME"|/|"") die "EVAL_HOME must be a scratch directory, not your home" ;; esac
  D=$H/Documents
  # The agent's own terminal is a tmux session. Give it a private server (socket paths must be short).
  TMUXDIR=${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/parachute-eval
  clients() { hyprctl clients -j; }
  title_of() { clients | jq -r --arg c "$1" '.[] | select(.class|test($c;"i")) | .title'; }   # titles of windows of a class
  tree_of() { HOME=$H "$P" tree --app "$1" --limit 600 2>/dev/null; }
  odf_text() { unzip -p "$1" content.xml 2>/dev/null; }
  # A LibreOffice that does not touch the eval profile: makes the fixture documents.
  lo_convert() { soffice "-env:UserInstallation=file://$H/.lo-fixtures" --headless --convert-to "$1" --outdir "$D" "$2" >/dev/null 2>&1; }
  open_app() { (cd "$H" && HOME=$H setsid "$@" >/dev/null 2>&1 &); }
  wait_window() { local i=0; until [ -n "$(title_of "$1")" ]; do sleep 0.5; i=$((i+1)); [ $i -gt 40 ] && return 1; done; sleep "${2:-2}"; }
  focus_ws() { hyprctl eval "hl.dispatch(hl.dsp.focus({workspace='$1'}))" >/dev/null 2>&1 || hyprctl dispatch workspace "$1" >/dev/null 2>&1; }
  CHROMIUM=(chromium "--user-data-dir=$H/chromium-profile" --force-renderer-accessibility --no-first-run --no-default-browser-check)
  fresh_home() {
    rm -rf "$H"; mkdir -p "$D" "$H/Downloads" "$H/.config/parachute" "$H/.config/libreoffice/4/user" "$H/.local/share/applications" "$TMUXDIR"
    : > "$H/.zshrc"; : > "$H/.bashrc"
    # No "Tip of the Day" on every start: a real user has dismissed it long ago.
    cat > "$H/.config/libreoffice/4/user/registrymodifications.xcu" <<XCU
<?xml version="1.0" encoding="UTF-8"?>
<oor:items xmlns:oor="http://openoffice.org/2001/registry" xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
<item oor:path="/org.openoffice.Office.Common/Misc"><prop oor:name="ShowTipOfTheDay" oor:op="fuse"><value>false</value></prop></item>
<item oor:path="/org.openoffice.Setup/Product"><prop oor:name="ooSetupLastVersion" oor:op="fuse"><value>99.9</value></prop></item>
</oor:items>
XCU
    # Every app Parachute opens gets the scratch HOME (see launch.rs: ~/.config/parachute/launch.json).
    local e="[\"env\",\"HOME=$H\""
    local files; files=$(command -v folio >/dev/null && echo folio || echo nautilus)
    cat > "$H/.config/parachute/launch.json" <<JSON
{ "chromium": $e,"chromium","--user-data-dir=$H/chromium-profile","--force-renderer-accessibility","--no-first-run","--no-default-browser-check"],
  "files": $e,"$files"], "folio": $e,"folio"], "nautilus": $e,"nautilus"], "org.gnome.Nautilus": $e,"nautilus"],
  "writer": $e,"soffice","--writer"], "libreoffice-writer": $e,"soffice","--writer"], "LibreOffice Writer": $e,"soffice","--writer"],
  "calc": $e,"soffice","--calc"], "libreoffice-calc": $e,"soffice","--calc"], "LibreOffice Calc": $e,"soffice","--calc"],
  "libreoffice": $e,"soffice"], "libreoffice-startcenter": $e,"soffice"],
  "papers": $e,"papers"], "org.gnome.Papers": $e,"papers"], "Document Viewer": $e,"papers"] }
JSON
  }
  run_agent() { HOME=$H TMUX_TMPDIR=$TMUXDIR XDG_DOCUMENTS_DIR=$D XDG_DOWNLOAD_DIR=$H/Downloads timeout "$TIMEOUT" "$P" run --yes --json --verbose --max-turns "$MAX_TURNS" "$1"; }
  before_task() {
    BEFORE=$(clients | jq -r '.[].address' | sort); ORIG_WS=$(hyprctl activeworkspace -j | jq -r .id)
    [ -n "${EVAL_WORKSPACE:-}" ] && focus_ws "$EVAL_WORKSPACE"; fresh_home
    # As when `parachute assistant` has been running since login: Parachute has connected to the
    # accessibility bus once (it announces itself there), before the task's apps are started.
    HOME=$H "$P" windows >/dev/null 2>&1
  }
  after_task() { # close only the windows this task opened
    local pid
    for pid in $(clients | jq -r --arg b "$BEFORE" '.[] | select(.address as $a | ($b|split("\n")|index($a)|not)) | .pid'); do kill "$pid" 2>/dev/null; done
    TMUX_TMPDIR=$TMUXDIR tmux kill-server 2>/dev/null; pkill -f -- "$H" 2>/dev/null; sleep 1
    for pid in $(clients | jq -r --arg b "$BEFORE" '.[] | select(.address as $a | ($b|split("\n")|index($a)|not)) | .pid'); do kill -9 "$pid" 2>/dev/null; done
    [ -n "${EVAL_WORKSPACE:-}" ] && focus_ws "$ORIG_WS"
  }
  rec_start() { gpu-screen-recorder -w "${EVAL_MONITOR:-screen}" -f 30 -o "$out/rec.mp4" >/dev/null 2>&1 & REC=$!; sleep 1; }
  rec_stop() { sleep 1; kill -INT "$REC"; wait "$REC" 2>/dev/null; mv "$out/rec.mp4" "$1" 2>/dev/null; }
fi

. "$TASKS_DIR/$platform.tasks"

# ---- run ------------------------------------------------------------------------------------
fails=0
for id in "${IDS[@]}"; do
  [ -z "$only" ] || [[ ",$only," == *",$id,"* ]] || continue
  before_task
  ( eval "${SETUP[$id]}" ) >"$out/$id.setup.log" 2>&1
  if [ $? = 77 ]; then   # the setup says this machine cannot run the task (see `needs` in the task files)
    after_task
    printf '%s\t%s\t%s\t%s\tskip\t-\t%s\t-\t0\n' "$platform" "$id" "${APP[$id]}" "$label" "$(tail -n 1 "$out/$id.setup.log")" | tee -a "$out/results.tsv"
    continue
  fi
  [ "${EVAL_RECORD:-0}" = 1 ] && rec_start
  t0=$(date +%s)
  run_agent "${TEXT[$id]}" >"$out/$id.json" 2>"$out/$id.log"
  secs=$(( $(date +%s) - t0 ))
  [ "${EVAL_RECORD:-0}" = 1 ] && rec_stop "$out/$id.mp4"
  sleep "${EVAL_SETTLE:-2}"
  if ( eval "${CHECK[$id]}" ) >"$out/$id.check.log" 2>&1; then res=pass; else res=FAIL; fails=$((fails+1)); fi
  after_task
  said=$(jq -r 'if has("ok") then (.ok|tostring) else "error" end' "$out/$id.json" 2>/dev/null || echo error)
  end=$(jq -r '.end // "-"' "$out/$id.json" 2>/dev/null || echo -); calls=$(jq -r '.model_calls // "-"' "$out/$id.json" 2>/dev/null || echo -)
  # what the agent claimed vs what is true
  case "$res/$said" in pass/true) note=ok ;; pass/*) note="done, but agent said $said" ;;
    FAIL/true) note="unverified: agent said done" ;; *) note="agent said $said, end=$end" ;; esac
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$platform" "$id" "${APP[$id]}" "$label" "$res" "$said" "$note" "$calls" "$secs" | tee -a "$out/results.tsv"
done
echo; report "$out"
[ "$fails" = 0 ]
