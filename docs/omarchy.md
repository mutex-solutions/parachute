# Talk to Parachute on Omarchy

`parachute listen` records what you say, turns it into a task, does the task with
the same agent loop as `parachute run`, says "On it." as soon as it understood
you, and speaks the result at the end.

It has the same shape as Omarchy's own dictation (`omarchy-dictation
start|stop|toggle`): one process records, and running the command again while it
records stops the recording.

| Command | Does |
|---|---|
| `parachute listen --once` | Record until you stop talking (see [turn detection](voice-turns.md)), then do the task. Running it again while it records stops the recording now (toggle). |
| `parachute listen --once --hold` | Record until `parachute listen --stop`. For a key you hold. |
| `parachute listen --stop` | Stop the recording of the running instance. For the key release. Does nothing when none runs. |
| `parachute listen` | The assistant that stays: after each task it listens for the next request, with no key press. See [A session](#a-session). |
| `parachute listen --plan` | As above, with the [plan check](voice-turns.md#plan-check): it says what it will do and waits for your yes. |
| `parachute listen --send MESSAGE` | Tell the running session `toggle`, `stop`, `cancel`, `dismiss`, `approve`, `reject` or `status`. Prints its answer. For keys and for the pill. |
| `parachute listen --audio FILE.wav` | Hear a WAV file instead of the microphone, paced in real time. For tests. |
| `parachute listen --list-mics` | The microphones, by ALSA name. Pick one with `--mic NAME` or `PARACHUTE_MIC`. |

Every run prints a timing line:

```
timing: end of speech -> transcript 770 ms (endpoint 499 ms + stt 270 ms, early stt used) | first audio 18 ms after transcript (789 ms after speech) | agent 3.0 s: 1 model calls 2635 ms, 1 actions 70 ms, observe 18 ms, check 285 ms | answer audio 327 ms after agent | total 4117 ms from end of speech
```

`--json` prints the same as one JSON object.

## A session

`parachute listen` without `--once` keeps the microphone open until you close it.

- **Next request:** when a task is done, just talk. Nothing is pressed.
- **Talk over it (barge-in):** start talking while it speaks an answer and it stops
  speaking and listens. It checks the words first, so its own voice from the
  speakers is not taken for you.
- **Stop:** say "stop" (or "cancel", "never mind") while it works, or press Esc
  (`parachute listen --send stop`). It says "Okay, stopped." at once, no further
  step runs, and it stays open. A model call in progress is abandoned.
- **You were not finished:** if it started too early and you go on talking within
  2.5 s, it stops, joins both parts and starts again with the whole request.
- **Close:** say "stop" while it listens, press the key again (`--send toggle`), or
  the close button (`--send dismiss`).
- Other speech while it works is ignored (and printed), so a conversation in the
  room does not start tasks.

What each message does in each state:

| Message | Listening | Asking (plan check) | Working |
|---|---|---|---|
| `toggle` (the key again) | ends the recording; with nothing said, closes | rejects and closes | stops the work and closes |
| `stop` (Esc) | as `toggle` | rejects the plan | stops the work, stays open |
| `cancel` | nothing | rejects the plan | stops the work, stays open |
| `dismiss` (close button) | closes | closes | stops and closes |
| `approve` / `reject` | nothing | answers the plan | nothing |
| `status` | `listening LEVEL` | `confirming LEVEL` | `working LEVEL` (LEVEL: microphone level in dBFS) |

On open speakers (no headphones): its own voice is never taken for a request, and
"stop" works. A whole request spoken over a loud answer is often lost, because
there is no echo canceller in between; wait for the answer to end, lower the
volume, use headphones, or set `PARACHUTE_BARGE_IN=off`.

## Settings

All from the environment.

| Variable | Meaning |
|---|---|
| `PARACHUTE_STT` | `local` (an OpenAI-compatible server at `SPEECH_BASE_URL`) or `elevenlabs`. Default: `local` when `SPEECH_BASE_URL` is set, else `elevenlabs` when `ELEVENLABS_API_KEY` is set. |
| `PARACHUTE_STT_MODEL` | Default `whisper-1` (local) or `scribe_v2` (ElevenLabs). For a speaches server, for example `istupakov/parakeet-tdt-0.6b-v3-onnx`. |
| `PARACHUTE_STT_LANGUAGE` | Optional language code. |
| `PARACHUTE_STT_EARLY` | `auto` (default): start transcribing in the pause at the end of a request, before the recording ends, but only when the speech server is on this computer or LAN. `on` also for cloud services (they may then be called twice). `off`. |
| `PARACHUTE_TTS` | `local`, `elevenlabs` or `off`. Default like `PARACHUTE_STT`; off when neither is set. |
| `PARACHUTE_TTS_MODEL`, `PARACHUTE_TTS_VOICE` | Default `tts-1` / `alloy` (local), `eleven_flash_v2_5` / a premade voice (ElevenLabs). For speaches with Kokoro: `speaches-ai/Kokoro-82M-v1.0-ONNX` / `af_heart`. |
| `PARACHUTE_TTS_RATE` | Sample rate of the local server's raw PCM (default 24000). A WAV reply is read from its header. |
| `SPEECH_BASE_URL`, `SPEECH_API_KEY` | The local speech server. |
| `ELEVENLABS_API_KEY` | ElevenLabs. |
| `PARACHUTE_MIC` | Microphone name or part of one (default: the default input, which PipeWire serves). |
| `PARACHUTE_TURN` | When a request counts as finished: `patient`, `normal` (default) or `fast`. All `PARACHUTE_TURN_*` values are in [turn detection](voice-turns.md). |
| `PARACHUTE_BARGE_IN` | `on` (default): talking over a spoken answer stops it. `off`: what is heard while Parachute speaks is dropped. |
| `PARACHUTE_PLAN_CHECK` | `on`: say the plan and wait for a yes before every task. Default off; "plan first: ..." asks for one task. |
| `PARACHUTE_PLAN_MODEL` | A (faster) model for the plan sentence. Default: the planner model. |

The model settings are the same as for `parachute run` (`PARACHUTE_API`, `PARACHUTE_MODEL`, ...).
`parachute` also reads all of these from `~/.config/parachute/env` (plain `NAME=value`
lines; the environment wins). `parachute doctor` checks the microphone, the speech
server and the keys; `parachute demo` says one sentence aloud.

Fixed phrases ("On it.", "Okay.") are cached in `~/.cache/parachute/tts`, so the
acknowledgement plays within about 20 ms of the transcript.

A run started from a key has no terminal to ask in, so risky steps (buy, send,
delete, system-changing shell commands) are refused unless you add `--yes`.

## Key bindings

`install.sh` sets all of this up when you say yes: the `parachute-listen` wrapper,
the bindings in a file of their own (`~/.config/hypr/parachute.lua` on Omarchy,
`parachute.conf` on plain Hyprland) and one line in your config that loads it.
`install.sh --uninstall` takes them out again. To do it by hand:

Hyprland starts commands without your shell's environment, so the bindings call a
small wrapper that loads the settings first. `~/.local/bin/parachute-listen`:

```sh
#!/bin/sh
# Keys and model settings for parachute listen (keep this file private: chmod 700).
set -a
. "$HOME/.config/parachute/env"   # PARACHUTE_API, PARACHUTE_MODEL, PARACHUTE_API_KEY, SPEECH_BASE_URL, ...
set +a
exec parachute listen "$@"
```

### Omarchy (Lua config)

Omarchy's config is Lua (`~/.config/hypr/bindings.lua`). `o.bind_hold` is the
helper Omarchy uses for push-to-talk dictation; it also runs the release when
another key is let go first, or when the config reloads during the hold.
Add this to your `bindings.lua` (the installer asks before it adds anything there):

```lua
-- Hold to talk to Parachute; let go to run what you said.
o.bind_hold("SUPER + ALT + P", "Talk to Parachute (hold)", "parachute-listen --once --hold",
  "Run what was said", "parachute-listen --stop")

-- Press once to talk; it stops by itself when you stop talking, or press again.
o.bind("SUPER + SHIFT + ALT + P", "Talk to Parachute (toggle)", "parachute-listen --once")
```

Keys already taken on Omarchy 4.6: `ALT + SPACE` and Right Alt (dictation),
`SUPER + ALT + SPACE` (Apps), `SUPER + CTRL + X` (Agents panel), `SUPER + CTRL + P`
(Power). Check yours with `hyprctl binds` before you pick another.

### Plain Hyprland (hyprlang)

```ini
# Hold to talk; `bindr` runs on release.
bind  = SUPER ALT, P, exec, parachute-listen --once --hold
bindr = SUPER ALT, P, exec, parachute-listen --stop
# Toggle
bind  = SUPER SHIFT ALT, P, exec, parachute-listen --once
```

Omarchy's helper notes that a plain release bind can be skipped when another key is
released during the hold (`default/hypr/helpers.lua`). If that happens, the
recording keeps going until you press the toggle key or run
`parachute listen --stop`. The Lua helper above handles this.

## Notes

- **Microphone:** captured through cpal on ALSA, which PipeWire serves on Omarchy
  (`pipewire-alsa`). Building needs the ALSA headers (`alsa-lib`, on Debian or
  Ubuntu `libasound2-dev`). With `--once` the microphone is open only while
  recording; a session keeps it open until it is closed.
- **Speech never sent for silence:** a recording without one 30 ms window above
  -55 dBFS is not transcribed.
- **Endpointing:** freefall's energy VAD (90 ms of voice opens; a steady noise such
  as a fan 10 dB under the speech closes after 750 ms), with the closing silence
  chosen per pause from the words heard so far: [turn detection](voice-turns.md).
- **No clipped first word:** the recording starts 400 ms before the voice was
  detected (`PARACHUTE_TURN_PRE_ROLL_MS`).
- **A warm local server:** when the speech server is local, `parachute listen`
  sends it one tiny request of each kind when it starts, so models are loaded by
  the time you finish talking.
- **Check a microphone:** `parachute listen --once --quiet --save-audio heard.wav`
  writes what it heard.
