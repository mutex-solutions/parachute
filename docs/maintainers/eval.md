# The eval set, for maintainers

`scripts/eval.sh` runs 31 everyday tasks with a real model and checks each result independently of the agent.
What it is, how to run it and what the results mean are in [Measuring real tasks](https://mutex.solutions/docs/parachute/concepts/eval/).

**Read [Safety](https://mutex.solutions/docs/parachute/concepts/eval/#safety) first.** The suite erases app data and approves every
risky step: use a disposable emulator or a desktop session you can give up.

Run it before and after a change to the core, a platform layer, a prompt or an app map, and put both runs in one
table with `scripts/eval.sh report BEFORE_DIR AFTER_DIR`.

## Add a task

The tasks live in `scripts/eval/android.tasks` and `scripts/eval/omarchy.tasks`. One task is one call:

```sh
task a-dark Settings "Turn on dark theme." \
  'sh_ cmd uimode night no; sh_ am force-stop com.android.settings' \
  '[ "$(sh_ cmd uimode night)" = "Night mode: yes" ]'
```

The first quoted line is the setup (a known start state), the second is the check (exit code 0 means pass).

Rules for a good task: the setup makes the start state the same every time; the check reads state the agent cannot fake by leaving something on screen; the request is what a person would say, not a click list.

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
