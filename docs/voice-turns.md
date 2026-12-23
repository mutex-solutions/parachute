# Turn detection and the plan check

Two things decide how a voice conversation with Parachute feels: when it decides
you have finished talking, and whether it asks before it acts. This page explains
both, how to tune them, and what a platform has to implement.

## Turn detection

### The problem

A fixed rule ("500 ms of silence ends the request") fails both ways. People pause
in mid-sentence for longer than that ("open the calculator and compute ... fifteen
per cent of 240"), and a short command ("stop") should not wait half a second.

On our test set (333 recordings, 283 of them with a pause of 0.4 to 1.5 s placed
in mid-sentence) a fixed silence does this:

| Fixed silence | Requests cut at the pause | Wait after the real end (median) |
|---|---|---|
| 500 ms (the old rule) | 77% | 470 ms |
| 700 ms | 60% | 680 ms |
| 1000 ms | 34% | 980 ms |
| 1500 ms | 18% | 1460 ms |
| 2000 ms | 0% | 1970 ms |

### What Parachute does

It reads the words. A local speech server transcribes the audio so far as soon as
a pause begins (this "early" transcript already existed, to save time at the end).
The words decide how long this pause may last:

| The words so far | Example | Silence that ends the turn (Normal) |
|---|---|---|
| Unfinished: they end in a comma, a dash, "...", or a word that needs more (and, to, the, for, with, open, compute, my, ...) | "Open the calculator and compute" | 1600 ms |
| Finished: a whole sentence with its full stop, or a yes/no/stop word | "Open the terminal and run git status." | 350 ms |
| Cannot tell (no transcript yet, or no punctuation) | "turn it up" | 600 ms |

While the transcript is on its way the turn is held open for at most 300 ms more,
but never past the longest silence.
A new pause is judged afresh. The rules are in
`crates/parachute-voice/src/semantic.rs`; the choice of silence is in
`crates/parachute-voice/src/turn.rs`.

Measured on the same test set, with the Normal preset:

| | Cut at the pause | Of those: pause after an unfinished clause | Wait after the real end (median / 90%) |
|---|---|---|---|
| Fixed 500 ms | 217 of 283 (77%) | 137 of 179 | 470 / 490 ms |
| Words (Whisper large-v3-turbo) | 92 of 283 (33%) | 13 of 179 | 450 / 460 ms |
| Words (Parakeet) | 93 of 283 (33%) | 21 of 179 | 450 ms |

So it cuts less than half as often and does not answer later. Two kinds of cut
remain:

- A pause after words that are a whole sentence ("Open Spotify and play some jazz
  ... on the kitchen speaker"). Nothing in the words says more is coming. This is
  104 of the 283 cases, and the reason for the next safety net.
- The speech-to-text invents an ending for a cut sentence ("... from Hanoi to"
  becomes "... from Hanoi to Sydney."). Whisper does this less than Parakeet.

**If it starts too early, nothing is lost.** In a session, speech that begins
within 2.5 s of the end of a request continues it: Parachute stops what it began,
joins the parts and starts again with the whole request
(`PARACHUTE_TURN_MERGE_MS`).

Without a local speech server (ElevenLabs only) there is no early transcript and
every pause gets the middle value, as before. `PARACHUTE_STT_EARLY=on` turns the
early transcript on for cloud services too (they are then called more than once
per request).

### Tuning

Pick a preset, then change single values if needed. All from the environment or
`~/.config/parachute/env`.

| Preset (`PARACHUTE_TURN`) | Finished / cannot tell / unfinished | For |
|---|---|---|
| `patient` | 600 / 1000 / 2500 ms | You think while you talk; long dictated requests. |
| `normal` (default) | 350 / 600 / 1600 ms | Most people. |
| `fast` | 250 / 400 / 1000 ms | Short commands, quick back and forth. |

| Variable | Meaning |
|---|---|
| `PARACHUTE_TURN_SILENCE_MS` | The middle silence ("cannot tell"). Setting only this one moves the other two only as far as needed to keep the order. |
| `PARACHUTE_TURN_MIN_SILENCE_MS` | The silence after finished words. |
| `PARACHUTE_TURN_MAX_SILENCE_MS` | The silence after unfinished words: the longest you will ever wait. |
| `PARACHUTE_TURN_SMART` | `auto` (default: the words, plus an audio model when the build has one), `text` (words only), `model`, `off` (always the middle silence: the old behaviour with `PARACHUTE_TURN_SILENCE_MS=500`). |
| `PARACHUTE_TURN_SENSITIVITY_DB` | The quietest sound that can count as voice, in dBFS (default -45). Lower (for example -55) for a quiet microphone; higher (-35) in a loud room. |
| `PARACHUTE_TURN_MARGIN_DB` | How far above the room noise voice must be (default 12). |
| `PARACHUTE_TURN_MAX_S` | The longest request, in seconds, from its first word (default 30). |
| `PARACHUTE_TURN_PRE_ROLL_MS` | Audio kept from before the voice was detected, so the first word is whole (default 400). With 0 the recording begins with the first word. |
| `PARACHUTE_TURN_MERGE_MS` | Speech starting this long after a request continues it (default 2500; 0 turns this off). |
| `PARACHUTE_TURN_MODEL_THRESHOLD` | For builds with an audio model: the probability from which it counts a turn as finished (default 0.5). |

`parachute listen` prints the values in use when it starts, and for each request
why it ended:

```
parachute listen: listening on "pipewire" (... turn normal (silence 350/600/1600 ms, smart auto, voice above -45 dBFS)) ...
parachute listen: heard "Open the calculator and compute fifteen percent of two hundred forty." (5230 ms of audio, ended: Vad(Silence) after 360 ms of silence, it sounded Complete, ...)
```

Symptoms and what to change:

| Symptom | Change |
|---|---|
| It starts while you are still thinking | `PARACHUTE_TURN=patient`, or raise `PARACHUTE_TURN_MAX_SILENCE_MS`. |
| It waits too long after you finish | `PARACHUTE_TURN=fast`, or lower `PARACHUTE_TURN_MIN_SILENCE_MS`. |
| It never notices you stopped (a fan, music) | Raise `PARACHUTE_TURN_SENSITIVITY_DB` or `PARACHUTE_TURN_MARGIN_DB`. |
| It does not hear a quiet voice | Lower `PARACHUTE_TURN_SENSITIVITY_DB`. |
| The first word is missing | Raise `PARACHUTE_TURN_PRE_ROLL_MS`. |

### An audio model (not in the default build)

`turn.rs` has a `TurnModel` trait for a model that judges from the sound of the
voice whether a turn is over. We measured Pipecat Smart Turn v3.2 (BSD-2-Clause,
code and weights; 8.7 MB as int8, 32 MB as fp32; about 45 ms on one CPU thread).
Alone it is worse than the words (38% cut with fp32, 55% with int8). Added to the
words under the rule "the words lead, the model can only ask for more patience" it
brings the cuts from 33% to 22-28%, at 90 ms more wait in the slowest tenth. That
gain did not justify an ONNX runtime and a 32 MB download in the default build, so
no model ships. The trait, the rule and the benchmark are in place for a later
opt-in feature.

To repeat the measurements: `cargo run --release -p parachute-voice --example
turn_bench -- CORPUS_DIR --stt-cache FILE` (the options are at the top of
`crates/parachute-voice/examples/turn_bench.rs`).

## Plan check

Off by default. With it, Parachute says in one or two sentences what it is about
to do, asks "Shall I go ahead?", and acts only after a yes.

Turn it on:

- for everything: `PARACHUTE_PLAN_CHECK=on`, or `parachute listen --plan`,
  `parachute run --plan "..."`;
- for one request: begin it with "plan first" ("Plan first: rename the folder
  Reports to Reports 2026."). Also "check with me first", "ask me first",
  "confirm first", "tell me the plan first", "show me the plan first". "Plan first aid
  training" is an ordinary task, not this phrase.

Answer:

| You say or do | Result |
|---|---|
| "yes", "go", "go ahead", "do it", "okay", "sure", "sounds good" ..., the pill's Go button (`parachute listen --send approve`) | It does the plan, and only the plan. |
| "no", "stop" (every stop word that works during a task), "cancel", "don't", "never mind" ..., the pill's No button (`--send reject`), Esc, or no answer within 30 s | Nothing is done. |
| Anything else: "no, use the other folder", "change it to twenty per cent", "but do it in Firefox" | A correction. It makes a new plan with it and asks again (at most three plans). |

A planner that says it cannot do the task ends the run with its reason; you are not asked.
The screen is read again before every new plan.

In a terminal (`parachute run --plan`) the plan is printed and the answer typed.

The plan check does not replace the approval of risky steps (buy, send, delete):
those are still asked one by one, as before.

Cost: one extra short model call before the work, and the exchange itself. Measured
on Omarchy with gpt-6.1-terra: 2.7 s for the first plan with the planner model,
1.2 s with a fast model for the plan (`PARACHUTE_PLAN_MODEL=deepseek-v41-flash`),
then about 4 s to speak the plan and the question, plus your answer. Each run
prints a line:

```
plan check: approved after 1 plan(s); planning 1161 ms (first plan 1161 ms), speaking and answer 5080 ms
```

### For platform authors

Everything is in `crates/parachute-core/src/agent/plan.rs`; no OS code.

```rust
pub trait PlanApprover {
    /// Blocking. Show or speak `request.plan`, then QUESTION; return the answer.
    fn review(&mut self, request: &PlanRequest) -> PlanDecision;
}
pub enum PlanDecision { Approve, Reject, Change(String) }
```

- `run_task_checked(platform, model, decider, approver, Some(PlanCheck { approver, always, model }), task, opts, log)`
  replaces `run_task`. It strips the "plan first" phrase, makes the plan, calls
  your `PlanApprover`, feeds corrections back, and runs the task with the approved
  plan attached. With `None` nobody can be asked: the phrase is removed and the
  task runs.
- `interpret(reply) -> PlanDecision` turns what the user said into a decision, so
  every platform understands the same words.
- A platform's approver should accept both speech and a tap, time out to `Reject`,
  and return `Reject` when the user dismisses the assistant.

Linux: `VoicePlan` in `crates/parachute/src/listen.rs` (speech, and the control
socket for the pill) and `TtyPlanApprover` in `crates/parachute/src/main.rs`.

## Android: what to build

Nothing in `android/` was changed for this. The specification:

> Status (android-app branch): built. The operation `turn` exists (`ondevice::turn`) and the
> assistant session uses it (`assist/Turn.kt`: an unfinished sentence waits for the rest, up to
> the preset's longest silence, and is joined with it); Settings has the three presets, your own
> silence value (300 to 2000 ms) and a "Smart end of turn" switch. The plan check runs through
> `plan::run_task_checked` with the host method `plan` (`assist/PlanCheck.kt`). Not built: the
> 2.5 s continuation after a task has started, and the spoken stop words while a task runs.

**1. Turn detection with the system recognizer.** `SpeechRecognizer` ends a turn
on its own silence rule, which cuts mid-sentence pauses, and the
`EXTRA_SPEECH_INPUT_*_SILENCE_LENGTH_MILLIS` extras are ignored by most on-device
recognizers. So do not rely on its end:

- Ask for partial results (already done). Keep the text of each `onPartialResults`.
- When `onEndOfSpeech` / `onResults` arrives, judge the final text with the same
  word rules. **Unfinished** (for example "open the calculator and compute"): do
  not run it. Show the text, restart the recognizer at once, and join what comes
  next to it. Give up waiting after the preset's longest silence (Normal: 1600 ms
  without a new partial result) and run what there is.
- **Finished** or **cannot tell**: run it at once. The recognizer has already
  waited its own silence, so add none.
- With our own recording (`Capture.kt`, the ElevenLabs path) there are no partial
  results: use `END_SILENCE_MS` as the middle value of the preset (600 ms for
  Normal instead of today's 700) and offer the three presets in Settings.
- Continuation: for 2.5 s after a task started from voice, a new utterance that
  is not a stop word cancels the run (`Core.nativeCancel`) and reruns the joined
  text. This catches the cuts the words cannot see.

To share the rules instead of porting them: `parachute-android` can depend on
`parachute-voice` with `default-features = false` (no audio device code; it builds
for Android) and add one JNI operation:

```
{"op":"turn","text":"open the calculator and compute","preset":"normal"}
  -> {"ok":true,"sense":"incomplete","silence_ms":1600}
```

backed by `parachute_voice::semantic::completeness` and
`parachute_voice::turn::TurnConfig::preset`. The word lists are English; other
languages fall back to "cannot tell", which is today's behaviour.

**2. Plan check.** In `ondevice.rs`, call `plan::run_task_checked` instead of
`agent::run_task`, with `always` from a new setting `plan_check` in the request's
`settings` and an approver that calls the host:

```
host.call("plan", {"summary": "...", "question": "Shall I go ahead?", "round": 1})
  -> {"answer":"approve"} | {"answer":"reject"} | {"said":"no, use the other folder"}
```

`said` goes through `plan::interpret`. On the Kotlin side the handler publishes
`UiState.Plan(summary)` (it exists in `UiBus`), speaks the summary and the
question, opens the microphone for one short answer, and returns on the first of:
`UiAction.PlanAnswer(go)` from the pill, a spoken answer, `UiAction.Stop` or
`Dismiss` (reject), 30 s (reject). The "plan first" phrase needs nothing: the core
strips it.

**3. Echo and barge-in.** While the phone speaks, the recognizer hears the
speaker. Either keep the microphone closed while speaking (simplest; today's
behaviour), or open `AudioRecord` with `VOICE_COMMUNICATION` (the system's echo
canceller) for a barge-in path. If barge-in is added, apply the same word check as
Linux (`parachute_voice::echo::talked_over`) before cutting the speech: only a
stop word or two words Parachute did not say count as the user.

**4. Stop.** "stop", "cancel", "never mind" as a whole utterance while a task runs
must call `Core.nativeCancel` (`parachute_voice::utterance::is_stop` has the list).
