# Configure Parachute with an AI agent

This page is written for AI coding agents (Claude Code, Codex and others) and for people
who edit files by hand. It is complete: every file, every key, every valid value, and how
to check the result. An agent that follows it needs nothing else.

## Copy-paste prompt

Give your coding agent this:

```text
Set up Parachute for me. Read docs/configure-with-an-agent.md in the Parachute repository
(https://github.com/mutex-solutions/parachute/blob/main/docs/configure-with-an-agent.md)
and follow it exactly. Ask me for anything you do not know (which model endpoint and
model, which API keys, whether I want voice, which key should open the assistant); do not
guess keys or URLs. Write settings with `parachute config set` (or edit
~/.config/parachute/config.toml and ~/.config/parachute/secrets.toml), never print my
keys back to me, then run `parachute config check`, `parachute config show` and
`parachute doctor` and fix what they report. Finish by telling me the key that opens the
assistant.
```

## The files

| File | Holds | Mode |
|---|---|---|
| `~/.config/parachute/config.toml` | Every setting that is not a secret | 0644 |
| `~/.config/parachute/secrets.toml` | API keys only | 0600 (Parachute creates it that way) |
| `~/.config/parachute/launch.json` | Optional launch overrides (which command opens an app) | 0644 |
| `~/.config/parachute/env` | Legacy: the `KEY=value` file of older setups. Still read, lowest precedence. | |

`$XDG_CONFIG_HOME/parachute` is used when `XDG_CONFIG_HOME` is set, and
`PARACHUTE_CONFIG_DIR` overrides both. `parachute config path` prints the real paths.

**Precedence**, highest first: environment variable → `config.toml` / `secrets.toml` →
legacy `env` file → built-in default. Every key is optional. A key that is absent uses its
default, so write only what differs.

**Format.** `config.toml` is TOML with one `[table]` per section below.
`secrets.toml` is flat TOML: `api_key = "..."`, no table header. Strings are quoted,
booleans are `true` / `false`, numbers are bare. Unknown keys and wrong types are reported
by `parachute config check` (they never crash Parachute: a file that does not parse is
ignored with a warning).

**Changes apply live**: every `parachute` command reads the files when it starts, and the
bar item and the Settings window watch them. Nothing needs a restart; an assistant that is
already open uses the new values from its next start. Key bindings are the exception: after changing
`[keys]`, run `parachute setup bindings`.

## Commands

| Command | Does |
|---|---|
| `parachute config path` | Print where the files are |
| `parachute config init` | Create both files with every key documented in comments (keeps existing files) |
| `parachute config show` | Every key, the value in use and where it comes from (file, environment, legacy env file, default). Secrets are masked. `--json` for machines. |
| `parachute config get KEY` | One value (`--reveal` to print a secret) |
| `parachute config set KEY VALUE` | Check the value and write it, keeping the file's comments. Secrets: leave VALUE out; the key is asked for, or read from stdin, so it stays out of the shell history |
| `parachute config unset KEY` | Back to the default |
| `parachute config check` | Validate both files; exit code 1 and one `problem:` line per fault |
| `parachute config edit` | Open `config.toml` in `$EDITOR` (`--secrets` for the other file) |
| `parachute config migrate` | Move the legacy `env` file into the new files (`--retire` renames it afterwards) |
| `parachute config schema` | This reference from the binary itself (`--markdown`, `--json`) |
| `parachute settings` | The Settings window (same files) |
| `parachute setup bar` | Add the top-bar item (asks, shows the diff, keeps a backup; `--remove` undoes) |
| `parachute setup bindings` | Write the Hyprland key bindings from `[keys]` (same safety; `--remove` undoes) |
| `parachute setup status` | Say whether the bar item and the bindings are installed |
| `parachute doctor` | Check the whole installation: files, model endpoint, speech, accessibility, desktop |
| `parachute demo` | Self-test without any AI |

`KEY` is `section.name`, for example `model.name`; secrets are `secrets.name`.
`set` refuses unknown keys and values outside the valid set and says what is valid, so an
agent can rely on its exit code (0 written, 1 refused).

## Steps for an agent

1. Run `parachute config path` and `parachute config show`. If `parachute` is not
   installed, stop and say so (install: see docs/getting-started-omarchy.md).
2. If `config show` or `config path` mentions a legacy env file, run
   `parachute config migrate` first.
3. Ask the user what you do not know. Never invent an endpoint, a model id or a key.
4. Write each setting with `parachute config set`. Put keys only in `secrets.*`.
5. Run `parachute config check`. Fix every `problem:` line.
6. Run `parachute doctor`. Fix what it reports, or tell the user what only they can fix
   (a missing key, a server that is down).
7. If the user wants the desktop pieces: `parachute setup bar --yes` and
   `parachute setup bindings --yes` (both print the diff of what they change).
8. Tell the user the key in `keys.toggle`, and that `parachute settings` opens the window.

Do not print secret values, do not put them in `config.toml`, and do not loosen the mode
of `secrets.toml`.

## Recipes

An OpenAI-compatible endpoint (OpenAI, OpenRouter, LiteLLM, vLLM, llama.cpp, Ollama):

```sh
parachute config set model.provider openai
parachute config set model.base_url https://api.openai.com/v1
parachute config set model.name gpt-6.1-terra
parachute config set secrets.api_key < "$FILE_WITH_THE_KEY"
```

Anthropic:

```sh
parachute config set model.provider anthropic
parachute config set model.name claude-sonnet-5-6
parachute config set secrets.api_key < "$FILE_WITH_THE_KEY"
```

A local model with Ollama (no key needed; any text works as the key):

```sh
parachute config set model.provider openai
parachute config set model.base_url http://localhost:11434/v1
parachute config set model.name qwen4:35b
parachute config set secrets.api_key ollama
```

Voice with a local speech server (speaches):

```sh
parachute config set voice.speech_base_url http://localhost:8000/v1
parachute config set voice.stt local
parachute config set voice.stt_model istupakov/parakeet-tdt-0.6b-v3-onnx
parachute config set voice.tts local
parachute config set voice.tts_model speaches-ai/Kokoro-82M-v1.0-ONNX
parachute config set voice.tts_voice af_heart
```

Voice with ElevenLabs:

```sh
parachute config set voice.stt elevenlabs
parachute config set voice.tts elevenlabs
parachute config set secrets.elevenlabs_api_key < "$FILE_WITH_THE_KEY"
```

No spoken answers: `parachute config set voice.tts off`.

It cuts me off / it waits too long: `parachute config set turn.preset patient` (or `fast`).
Presets set three silences (finished / unknown / unfinished, in ms): `patient` 600 / 1000 /
2500, `normal` 350 / 600 / 1600, `fast` 250 / 400 / 1000. The raw `turn.*_silence_ms` keys
override single values.

Show the plan and wait for a yes before acting: `parachute config set assistant.plan_check true`.

The same as a file, `~/.config/parachute/config.toml`:

```toml
[model]
provider = "openai"
base_url = "https://api.openai.com/v1"
name = "gpt-6.1-terra"

[assistant]
plan_check = true

[voice]
stt = "local"
tts = "off"
speech_base_url = "http://localhost:8000/v1"

[turn]
preset = "patient"

[keys]
toggle = "SUPER + ALT + P"
```

and `~/.config/parachute/secrets.toml` (mode 0600):

```toml
api_key = "sk-..."
```

Launch overrides, `~/.config/parachute/launch.json`: a JSON object, app name or desktop
entry id → command and arguments.

```json
{ "chromium": ["chromium", "--user-data-dir=/home/me/.config/chromium-work"] }
```

## Every key

Generated from the binary (`parachute config schema --markdown`); the binary is the truth.
The same tables, with more notes for people, are in [configuration.md](configuration.md).
"(unset)" means the key has no default and the built-in behaviour described applies.
`auto` values leave the choice to Parachute.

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

Notes on keys:

- `keys.toggle`, `keys.hold` and `keys.stop` use Hyprland's names joined by ` + `: modifiers `SUPER`,
  `ALT`, `CTRL`, `SHIFT`, then one key (`P`, `SPACE`, `F9`, ...). They take effect when
  `parachute setup bindings` writes them to `~/.config/hypr/parachute.lua`. Check for a
  clash first with `hyprctl binds`; the setup command warns when the key is taken.
- `model.provider = "auto"` picks Anthropic when only an Anthropic key is in the
  environment, else OpenAI style. Set it explicitly when you set `model.base_url`.
- `checker.model = "planner"` checks with the planning model; empty picks a fast model on
  the same endpoint.
- `checker.jev` only matters when a TypeSafe key is set, here or in the environment.
- Environment variables that Parachute also honours without a config key:
  `ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN`, `ANTHROPIC_BASE_URL`, `OPENAI_API_KEY`,
  `OPENAI_BASE_URL` (used when the `PARACHUTE_*` ones and the files say nothing). Their keys
  are not sent to another `model.base_url`, such as a local server; `parachute config show`
  says which one is used or left out.

## Android

The Android app is not configured with files or with `parachute config`. Its settings
live in the app and its keys in the Android Keystore, so the user enters them on the
phone: the form at the top of Settings (provider, address, key, model, voice in, voice out,
TypeSafe Jev key, "Save and test"). Walk the user through [getting-started-android.md](getting-started-android.md); do not ask them to
paste a key into a chat. Debug builds (not the released APK) also accept settings over
`adb`; see `android/app/src/debug/java/dev/parachute/android/DebugReceiver.kt`.

## Verify

```sh
parachute config check     # "ok: ..." and exit 0, or "problem: ..." lines and exit 1
parachute config show      # the values in use and their source
parachute doctor           # the whole installation, including a call to the model endpoint
parachute demo             # self-test without any AI
parachute setup status     # bar item and key bindings
```

A correct setup shows `ok` from `config check`, the model and endpoint you set under
`[model]` in `config show` with source `file`, `secrets.api_key` masked (not `(unset)`),
and no failing line in `parachute doctor`.
