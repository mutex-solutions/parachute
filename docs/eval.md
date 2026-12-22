# The eval set: does Parachute really finish everyday tasks?

`scripts/eval.sh` runs a fixed set of everyday tasks and checks each result **independently of the agent**. The agent saying "done" counts for nothing here: after every task a check reads the real state (a system setting, a file on disk, a row in the contacts database, a window title) and decides pass or fail.

Use it before and after a change to the core, a platform layer, a prompt or an app map.

## Run it

```sh
cargo build --release
# Android: a phone or emulator with the Parachute app installed and its accessibility service on
scripts/eval.sh android --serial emulator-5554 --model <model>
# Omarchy (Hyprland): run inside your desktop session
scripts/eval.sh omarchy --model <model>

scripts/eval.sh list android              # the tasks
scripts/eval.sh android --only a-dark,a-alarm --model <model>
scripts/eval.sh report DIR1 DIR2 ...      # one table from several runs (for example before and after)
```

The model and key come from the usual `PARACHUTE_*` variables or your config. Each run writes `results.tsv`, and per task the outcome (`<id>.json`), the full planner log (`<id>.log`) and the check's output. `EVAL_RECORD=1` also records a video of every task.

The exit code is 0 only when every task passed, so the script can gate a release.

## What the result line says

| Result | Agent said | Meaning |
|---|---|---|
| pass | done | Worked. |
| pass | failed | The task was done, but the agent did not know (it could not verify its own work). |
| FAIL | done | **Unverified success**: the agent claimed a result that is not there. The worst case. |
| FAIL | failed | The agent could not do it and said so. |
| skip | - | This machine cannot run the task (for example Calendar without a Google account). Not counted. |

## The tasks

- **Android (16):** Settings (dark theme, Wi-Fi, screen timeout, airplane mode), Clock (alarm, timer, world clock), Contacts (add, favourite, delete), Calendar (event), Chrome (open a page, follow a link, search), Files (new folder, rename).
- **Omarchy (15):** Files (new folder, rename, trash), LibreOffice Writer (write and save, append, export PDF, find and replace), Chromium (open a page, follow a link, search, site navigation), LibreOffice Calc (formula, edit a cell), Papers (open a PDF, go to a page). No task needs a terminal.

They live in `scripts/eval/android.tasks` and `scripts/eval/omarchy.tasks`. One task is one call:

```sh
task a-dark Settings "Turn on dark theme." \
  'sh_ cmd uimode night no; sh_ am force-stop com.android.settings' \   # setup: a known start state
  '[ "$(sh_ cmd uimode night)" = "Night mode: yes" ]'                   # check: exit 0 = pass
```

Rules for a good task: the setup makes the start state the same every time; the check reads state the agent cannot fake by leaving something on screen; the request is what a person would say, not a click list.

## Safety

- **Omarchy:** every task runs with a scratch `HOME` (`EVAL_HOME`, default `~/.local/state/parachute-eval/home`) that is wiped before each task. Files, LibreOffice, Chromium and Papers are started with that `HOME`, and the agent's own terminal is a private tmux server with it, so your documents, browser profile and shell history are not touched. Only windows the task opened are closed afterwards. `EVAL_WORKSPACE` moves the run to a workspace of its own.
- **Close Files first.** The Omarchy file manager runs as one instance. If a Files window is already open, the tasks reuse it, and it shows your real home, not the scratch one. A Files task can then create or rename things in your real `~/Documents`.
- **Android:** the setup clears the data of Clock, Contacts' storage and the Files app, and changes settings (dark theme, Wi-Fi, screen timeout). Use an emulator or a test phone.

## Reading failures

Open `<id>.log`. It has, per turn, the view the planner saw, its reply, each step with how the platform did it, and the checker's verdict. The usual causes, and where they are fixed:

| Cause | Looks like | Fixed in |
|---|---|---|
| App not ready | the view after `open` still shows the old window | platform (`open` waits for the window) |
| Blind app | `window "..." app "..."` with no nodes under it | platform (accessibility switches), or the app itself |
| Wrong or unreachable element | `reason: ambiguous`, `missing` | language (`nth`, `long_click`), app map |
| Double input | the same `open` or `type` twice in the log | agent loop (history says what already ran) |
| Unverified | `FAIL` with "agent said done" | platform reports honestly (a key that changed nothing), goal and checker |
| Gave up early | `{"fail": ...}` after one or two turns | prompt, app map |
