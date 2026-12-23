---
title: Configuration
description: Every setting of Parachute on Linux, with the files, the commands, and every key with its type, default and meaning.
sidebar:
  order: 2
---

Every setting of Parachute on Linux: the files, the commands, and every key with its type,
default and meaning. The key tables are generated from the code, so they are always right
for the version you are reading.

The Android app keeps its settings inside the app; see
[Getting started on Android](https://mutex.solutions/docs/parachute/start/android/#5-settings).

## The files

| File | Holds | Mode |
|---|---|---|
| `~/.config/parachute/config.toml` | Every setting that is not a secret | 0644 |
| `~/.config/parachute/secrets.toml` | API keys only | 0600 |
| `~/.config/parachute/launch.json` | Optional: which command opens an app | 0644 |
| `~/.config/parachute/maps/*.json` | Optional: your own hints for apps | 0644 |
| `~/.config/parachute/env` | Old format (`NAME=value` lines). Still read, lowest priority. | 0600 |

`parachute config path` prints the real paths. `$XDG_CONFIG_HOME/parachute` is used when
`XDG_CONFIG_HOME` is set, and `PARACHUTE_CONFIG_DIR` overrides both.

Where a value comes from, highest priority first:

1. an environment variable (the "Environment" column below);
2. `config.toml` or `secrets.toml`;
3. the old `env` file;
4. the built-in default.

Every key is optional. Write only what differs from the default.

`config.toml` has one `[table]` per section. `secrets.toml` is flat: `api_key = "..."`,
with no table header.

```toml
# ~/.config/parachute/config.toml
[model]
provider = "openai"
base_url = "https://api.openai.com/v1"
name = "gpt-6.1-terra"

[turn]
preset = "patient"
```

```toml
# ~/.config/parachute/secrets.toml
api_key = "sk-..."
```

## The commands

```sh
parachute config path                       # where the files are
parachute config init                       # create both files, every key in comments
parachute config show                       # every value in use and where it comes from
parachute config get model.name             # one value
parachute config set model.name gpt-6.1-terra
parachute config set secrets.api_key        # asks for the key, or reads it from a pipe
parachute config unset model.name           # back to the default
parachute config check                      # unknown keys, wrong types, loose permissions
parachute config edit                       # open config.toml in your editor
parachute config migrate                    # move the old env file into the new files
parachute config schema --markdown          # the tables below (--json for programs)
```

These lines edit one value each. They are not a model setup: a model needs the provider,
the URL, the name and the key together, in that order. For OpenAI:

```sh
parachute config set model.provider openai
parachute config set model.base_url https://api.openai.com/v1
parachute config set model.name gpt-6.1-terra
parachute config set secrets.api_key          # asks for the key; keys go under secrets.*
```

With only a name and a key, `model.provider` stays `auto`, and Parachute asks you to choose
when it cannot tell whose key it is. The other recipes are in
[Getting started, step 4](https://mutex.solutions/docs/parachute/start/omarchy/#4-set-up-the-model-the-voice-and-the-checker).

`set` checks the value before it writes and keeps the comments in the file:

```console
$ parachute config set model.provider gemini
Error: model.provider must be one of auto, openai, anthropic (got "gemini")
$ parachute config set secrets.api_key
secrets.api_key (not shown): 
secrets.api_key = sk-••••ey  (/home/me/.config/parachute/secrets.toml)
$ parachute config check
ok: /home/me/.config/parachute/config.toml and /home/me/.config/parachute/secrets.toml
```

Secrets are masked everywhere. `parachute config get secrets.api_key --reveal` prints one.
The two `base_url` settings take no user name, password or `?query`: a key in an address would
end up in logs. Put it under `secrets.*`.

The agent's shell and the apps Parachute opens do not get any variable that ends in `_API_KEY`
or `_AUTH_TOKEN`. An agent terminal opened by an older version keeps them until you end it:
`tmux kill-session -t parachute`, or `tmux kill-server` if Parachute started the tmux server.

Changes apply the next time a `parachute` command starts. An assistant that is already
open keeps its values until you close and open it. Key bindings are the exception: after a
change in `[keys]`, run `parachute setup bindings`.

The Settings window (`parachute settings`) edits the same two files. Its first page, "Set up
Parachute", has the keys most people need: the model, voice in, voice out and the TypeSafe
Jev key. `parachute setup check` tries them: one tiny request to each service that is set
up, and a line per section saying that it works or what to fix.

### Speech without any setting

When no speech server and no ElevenLabs key is set, Parachute uses what is on the computer:

- **Voice in:** the dictation tool chosen in Omarchy (Setup > Defaults > Dictation), else
  another installed one: `voxtype`, `hex`, `superwhisper`. Parachute records the request
  itself and hands the tool a WAV file. Voxtype and Hex run on the computer. Superwhisper
  uses the model chosen in its own settings, which may be in the cloud, and lists requests
  in its history.
- **Voice out:** `piper` (with a voice in `~/.local/share/piper` or `piper-voices`), else
  `espeak-ng`, else `spd-say`. With none of them, answers are shown and not spoken.

`voice.stt_command` and `voice.tts_command` name another tool or any command of yours.

## Every key

<!-- generated:begin (scripts/gen-config-docs.sh; do not edit by hand) -->

### `[model]` — Model (config.toml)

The model that plans the work, and where it is served.

| Key | Type | Default | Environment | Meaning | Example |
|---|---|---|---|---|---|
| `model.provider` | "auto" \| "openai" \| "anthropic" | `auto` | `PARACHUTE_API` | Which API the endpoint speaks. `openai` covers every OpenAI-compatible server (OpenRouter, Ollama, llama.cpp, vLLM, LiteLLM). `auto` goes by the endpoint and the key, and asks you to choose when they do not say whose key it is. | `provider = "openai"` |
| `model.base_url` | string | (unset) | `PARACHUTE_BASE_URL` | Address of the model server. Empty: https://api.anthropic.com or https://api.openai.com/v1, by API style. | `base_url = "http://localhost:11434/v1"` |
| `model.name` | string | (unset) | `PARACHUTE_MODEL` | Model id as the endpoint knows it. Empty: the provider default. | `name = "gpt-6.1-terra"` |
| `model.max_turns` | integer 1..100 | `12` | `PARACHUTE_MAX_TURNS` | How many times the model may plan before Parachute gives up on a task. | `max_turns = 12` |
| `model.stream` | boolean | `true` | `PARACHUTE_STREAM` | Run each step as soon as the model has written it, instead of waiting for the whole reply. | `stream = true` |
| `model.prewarm` | boolean | `true` | `PARACHUTE_PREWARM` | Connect to the model and the checker before the first call, to save a handshake. | `prewarm = true` |
| `model.target_maps` | boolean | `true` | `PARACHUTE_TARGET_MAPS` | Show the model Parachute's hints for the apps a task names. | `target_maps = true` |
| `model.plan_model` | string | (unset) | `PARACHUTE_PLAN_MODEL` | A (faster) model for the sentence of the plan check. Empty: the planning model. | `plan_model = "deepseek-v41-flash"` |

### `[checker]` — Checker (config.toml)

How Parachute checks that a task is really done.

| Key | Type | Default | Environment | Meaning | Example |
|---|---|---|---|---|---|
| `checker.model` | string | (unset) | `PARACHUTE_CHECK_MODEL` | The model that checks a task is done. Empty: a fast model on the same endpoint. `planner`: the planning model itself. | `model = "gpt-6.3-astra"` |
| `checker.early_check` | boolean | `true` | `PARACHUTE_EARLY_CHECK` | Check for done as soon as the screen could show it, without waiting for the planner to say so. | `early_check = true` |
| `checker.jev` | boolean | `true` | `PARACHUTE_JEV` | Ask TypeSafe Jev first when `secrets.typesafe_api_key` is set. Off: Jev is never asked, wherever its key is set; only the check model decides. | `jev = true` |
| `checker.jev_model` | string | `jev-latest` | `PARACHUTE_JEV_MODEL` | The Jev model id. | `jev_model = "jev-latest"` |

### `[assistant]` — Assistant (config.toml)

How the assistant behaves while it works.

| Key | Type | Default | Environment | Meaning | Example |
|---|---|---|---|---|---|
| `assistant.plan_check` | boolean | `false` | `PARACHUTE_PLAN_CHECK` | Say and show what Parachute is about to do and wait for your yes before it acts. | `plan_check = true` |

### `[voice]` — Voice (config.toml)

Speech to text, text to speech and the microphone.

| Key | Type | Default | Environment | Meaning | Example |
|---|---|---|---|---|---|
| `voice.stt` | "auto" \| "local" \| "elevenlabs" \| "command" | `auto` | `PARACHUTE_STT` | `local`: an OpenAI-compatible speech server at `voice.speech_base_url`. `command`: a dictation tool on this computer (`voice.stt_command`). `auto`: local when that URL is set, else ElevenLabs when its key is set, else the dictation tool. | `stt = "local"` |
| `voice.stt_command` | string | (unset) | `PARACHUTE_STT_COMMAND` | A dictation tool by name (`superwhisper`, `voxtype`, `hex`), or a command that takes a WAV file (`{file}`) and prints the words. Empty: the tool Omarchy uses. | `stt_command = "voxtype"` |
| `voice.stt_model` | string | (unset) | `PARACHUTE_STT_MODEL` | Empty: `whisper-1` (local) or `scribe_v2` (ElevenLabs). | `stt_model = "istupakov/parakeet-tdt-0.6b-v3-onnx"` |
| `voice.stt_language` | string | (unset) | `PARACHUTE_STT_LANGUAGE` | Language code of your speech. Empty: detect. | `stt_language = "en"` |
| `voice.stt_early` | "auto" \| "on" \| "off" | `auto` | `PARACHUTE_STT_EARLY` | Start transcribing in the pause at the end of a request. `auto`: only for a speech server on this computer or LAN. | `stt_early = "auto"` |
| `voice.tts` | "auto" \| "local" \| "elevenlabs" \| "command" \| "off" | `auto` | `PARACHUTE_TTS` | Who speaks the answers. `command`: a program on this computer (`voice.tts_command`). `off`: silent. `auto`: like speech to text. | `tts = "off"` |
| `voice.tts_command` | string | (unset) | `PARACHUTE_TTS_COMMAND` | `spd-say`, or a command that gets the text on stdin and writes WAV or raw PCM to stdout. Empty: a voice found on this computer. | `tts_command = "espeak-ng --stdin --stdout"` |
| `voice.tts_model` | string | (unset) | `PARACHUTE_TTS_MODEL` | Empty: `tts-1` (local) or `eleven_flash_v2_5` (ElevenLabs). | `tts_model = "speaches-ai/Kokoro-82M-v1.0-ONNX"` |
| `voice.tts_voice` | string | (unset) | `PARACHUTE_TTS_VOICE` | Empty: `alloy` (local) or a premade ElevenLabs voice. | `tts_voice = "af_heart"` |
| `voice.tts_rate` | integer 8000..96000 | `24000` | `PARACHUTE_TTS_RATE` | Sample rate of raw PCM from the local server or the speaking command, in Hz. | `tts_rate = 24000` |
| `voice.speech_base_url` | string | (unset) | `SPEECH_BASE_URL` | Base URL of the local OpenAI-compatible speech server (speaches, for example). | `speech_base_url = "http://localhost:8000/v1"` |
| `voice.mic` | string | (unset) | `PARACHUTE_MIC` | A microphone name or part of one (see `parachute listen --list-mics`). Empty: the default input. | `mic = "MV7"` |

### `[turn]` — Turn detection (config.toml)

How Parachute decides you have finished speaking. Pick a preset; raw values override it.

| Key | Type | Default | Environment | Meaning | Example |
|---|---|---|---|---|---|
| `turn.preset` | "patient" \| "normal" \| "fast" | `normal` | `PARACHUTE_TURN` | `patient` waits longer before it decides you are done, `fast` answers sooner. | `preset = "patient"` |
| `turn.smart` | "auto" \| "text" \| "model" \| "off" | `auto` | `PARACHUTE_TURN_SMART` | Judge from the words whether a request sounds finished: by rules (`text`), with a model (`model`), both when available (`auto`), or silence only (`off`). | `smart = "auto"` |
| `turn.silence_ms` | integer 100..10000 | (unset) | `PARACHUTE_TURN_SILENCE_MS` | Silence that ends a turn when nothing else is known, in ms. Empty: from the preset. | `silence_ms = 700` |
| `turn.min_silence_ms` | integer 100..10000 | (unset) | `PARACHUTE_TURN_MIN_SILENCE_MS` | Silence that ends a turn when the request sounds finished, in ms. Empty: from the preset. | `min_silence_ms = 300` |
| `turn.max_silence_ms` | integer 100..20000 | (unset) | `PARACHUTE_TURN_MAX_SILENCE_MS` | Silence that ends a turn when the request sounds unfinished, in ms. Empty: from the preset. | `max_silence_ms = 1500` |
| `turn.merge_ms` | integer 0..30000 | `2500` | `PARACHUTE_TURN_MERGE_MS` | If it started too early and you go on talking within this long, in ms, both parts are joined into one request. 0: never join. | `merge_ms = 4000` |
| `turn.barge_in` | boolean | `true` | `PARACHUTE_BARGE_IN` | Start talking while it speaks and it stops speaking and listens. Off: it ignores what it hears while it speaks. | `barge_in = false` |
| `turn.sensitivity_db` | number -70..-10 | `-45` | `PARACHUTE_TURN_SENSITIVITY_DB` | The quietest level that counts as voice, in dBFS. Lower hears softer speech. | `sensitivity_db = -50` |
| `turn.margin_db` | number 3..40 | `12` | `PARACHUTE_TURN_MARGIN_DB` | How far above the room's noise voice must be, in dB. | `margin_db = 12` |
| `turn.max_s` | number 2..300 | `30` | `PARACHUTE_TURN_MAX_S` | The longest single request, in seconds. | `max_s = 30` |
| `turn.pre_roll_ms` | integer 0..2000 | `400` | `PARACHUTE_TURN_PRE_ROLL_MS` | Audio kept from before your first word, in ms. | `pre_roll_ms = 400` |

### `[look]` — Look (config.toml)

Colours and motion of the pill, the screen glow and this window.

| Key | Type | Default | Environment | Meaning | Example |
|---|---|---|---|---|---|
| `look.follow_theme` | boolean | `true` | `PARACHUTE_FOLLOW_THEME` | Take colours and font from the current Omarchy theme and follow theme switches live. Off: Parachute's own colours. | `follow_theme = true` |
| `look.reduce_motion` | "auto" \| "on" \| "off" | `auto` | `PARACHUTE_REDUCE_MOTION` | `on`: still gradients and no screen glow animation. `auto`: follow the desktop's setting. | `reduce_motion = "on"` |
| `look.shape` | "pill" \| "theme" | `pill` | `PARACHUTE_SHAPE` | `pill`: fully round ends. `theme`: the corner rounding of your Hyprland windows. | `shape = "theme"` |

### `[keys]` — Key bindings (config.toml)

The keys `parachute setup bindings` writes for Hyprland.

| Key | Type | Default | Environment | Meaning | Example |
|---|---|---|---|---|---|
| `keys.toggle` | string | `SUPER + ALT + P` | — | The key that opens Parachute; it stays on top until you press it again. Hyprland syntax. Empty: no key. | `toggle = "SUPER + ALT + P"` |
| `keys.hold` | string | (unset) | — | Optional key to hold while you speak; letting go runs the request. Empty: no key. | `hold = "SUPER + SHIFT + ALT + P"` |
| `keys.stop` | string | `SUPER + ALT + ESCAPE` | — | The key that stops Parachute's work from anywhere. (While it works, Esc alone stops it too.) Empty: no key. | `stop = "SUPER + ALT + ESCAPE"` |

### `[advanced]` — Advanced (config.toml)

Limits for reading the screen, and debugging.

| Key | Type | Default | Environment | Meaning | Example |
|---|---|---|---|---|---|
| `advanced.max_nodes` | integer 50..5000 | (unset) | `PARACHUTE_MAX_NODES` | The most accessibility nodes read from a window. Empty: the built-in limit. | `max_nodes = 800` |
| `advanced.tree_deadline_ms` | integer 50..10000 | (unset) | `PARACHUTE_TREE_DEADLINE_MS` | The longest one screen read may take, in ms. Empty: the built-in limit. | `tree_deadline_ms = 600` |
| `advanced.hypr_exec` | boolean | `false` | `PARACHUTE_HYPR_EXEC` | Always start apps with Hyprland's exec dispatcher. | `hypr_exec = false` |
| `advanced.debug` | boolean | `false` | `PARACHUTE_DEBUG` | Print how the screen was read. | `debug = false` |

### `[secrets]` — Keys and tokens (secrets.toml)

API keys. Stored in secrets.toml (mode 0600), never in config.toml.

| Key | Type | Default | Environment | Meaning | Example |
|---|---|---|---|---|---|
| `secrets.api_key` | string | (unset) | `PARACHUTE_API_KEY` | The key for the model endpoint. | `api_key = "sk-..."` |
| `secrets.speech_api_key` | string | (unset) | `SPEECH_API_KEY` | The key for the local speech server, when it wants one. | `speech_api_key = "sk-..."` |
| `secrets.elevenlabs_api_key` | string | (unset) | `ELEVENLABS_API_KEY` | For ElevenLabs speech to text and text to speech. | `elevenlabs_api_key = "sk_..."` |
| `secrets.typesafe_api_key` | string | (unset) | `TYPESAFE_API_KEY` | TypeSafe Jev double-checks that a task is really done before Parachute says so. Optional, recommended. | `typesafe_api_key = "ts_..."` |

<!-- generated:end -->

## Notes on some keys

- **`model.provider = "auto"`** goes by the endpoint (`api.openai.com`, `api.anthropic.com`),
  then by the key: `ANTHROPIC_API_KEY` or `OPENAI_API_KEY`, or how the key starts
  (`sk-ant-`, `sk-proj-`). With both keys set it uses Anthropic; set `model.provider` to
  choose. Any other `secrets.api_key` without an endpoint is sent nowhere:
  Parachute asks you to choose. With your own `model.base_url` it speaks the Anthropic
  style, so set `openai` for an OpenAI-compatible server.
- **`checker.model`**: empty picks a fast model on the same endpoint (`claude-haiku-5-5` on
  the Anthropic API, `deepseek-v41-flash` on gateways) and falls back to the planning
  model when the endpoint does not serve it. `planner` always checks with the planning
  model.
- **`checker.jev`** only matters when a TypeSafe key is set, here or in the environment.
- **`turn.preset`** sets three silences in ms (request sounds finished / unknown /
  unfinished): `patient` 600 / 1000 / 2500, `normal` 350 / 600 / 1600, `fast` 250 / 400 /
  1000. The `turn.*_silence_ms` keys override single values. More in
  [Turn detection and the plan check](https://mutex.solutions/docs/parachute/use/turn-detection-and-plan-check/).
- **`[keys]`** use Hyprland's names joined by ` + `: modifiers `SUPER`, `ALT`, `CTRL`,
  `SHIFT`, then one key (`P`, `SPACE`, `F9`, ...). `parachute setup conflicts` lists keys
  that Hyprland already uses; it asks the running session, so without one it prints nothing.
- **Other environment variables.** When the `PARACHUTE_*` variables and the files say
  nothing, Parachute also reads `ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN`,
  `ANTHROPIC_BASE_URL`, `OPENAI_API_KEY` and `OPENAI_BASE_URL`. `ANTHROPIC_MODEL` is used
  only when the Anthropic style is spoken. A key from these variables goes only to that
  vendor's own address, or to the one in its `*_BASE_URL`. With any other
  `model.base_url` (Ollama, a gateway) it is not sent; if that server wants it, save it as
  `secrets.api_key`. `parachute config show` says which of them is used or left out.
  `PARACHUTE_ENV_FILE` names
  the old-format env file to read instead; set it to nothing to read none.

## Launch overrides

`~/.config/parachute/launch.json` maps an app name (or desktop entry id) to the command
that opens it. Use it to give the agent its own browser profile, for example:

```json
{"chromium": ["chromium", "--user-data-dir=/home/me/agent-profile", "--force-renderer-accessibility"]}
```

The Settings window has a page for this file ("App commands").

## App maps

An app map is a short list of hints for an app the model often gets wrong (which button
does what, a faster way to do a common thing). Built-in maps are in
[`crates/parachute-core/maps/`](https://github.com/mutex-solutions/parachute/tree/main/crates/parachute-core/maps). Add your own, in the same
format, as `~/.config/parachute/maps/<app-id>.json`.
