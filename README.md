# Parachute

An open screen agent for Linux and Android. You give it a task in plain words, and it does the task in your apps.

Parachute reads apps through their accessibility tree, not screenshots. A model writes a short program (click this, type that, wait until this holds). Parachute runs it locally and checks every step against a fresh read of the screen. It asks you before anything risky, such as Buy, Pay, Send, Call, Delete or a shell command that changes the system.

Status: early. Omarchy (Hyprland) is the first-class desktop. GNOME works too. Android runs on the phone itself, with voice.

## Layout

| Crate | What it is |
|---|---|
| `parachute-core` | Shared by every platform: the program language and runtime, the agent loop, model clients, prompts, app maps, safety policy and done-checkers. |
| `parachute-android` + `android/` | The Android platform and app: accessibility service, on-device agent with voice, or driven from a computer over ADB. |
| `parachute-linux` | The Linux platform: AT-SPI accessibility, Hyprland IPC, keyboard input, app launching, and the agent's own terminal (tmux). |
| `parachute-voice` | Microphone, endpointing, speech-to-text and text-to-speech backends, playback. |
| `parachute` | The `parachute` command. |

## Build

```sh
cargo build --release
```

Linux needs `at-spi2-core` (installed on GNOME and Omarchy) and `tmux` for terminal tasks. For keyboard input on Hyprland, your user must be able to write `/dev/uinput` (group `uinput` or `input`). On GNOME Wayland no setup is needed.

Chromium and Chrome expose web pages to accessibility only when started with `--force-renderer-accessibility`.

## Try it

Set a model. Any Anthropic Messages or OpenAI chat-completions endpoint works:

```sh
export PARACHUTE_API=anthropic          # or openai
export PARACHUTE_API_KEY=...
export PARACHUTE_MODEL=...              # e.g. a Claude or GPT model id
export PARACHUTE_BASE_URL=...           # optional, for a gateway
export PARACHUTE_CHECK_MODEL=...        # optional, the model for the final "is it done?" check (see below)
export TYPESAFE_API_KEY=...             # optional, TypeSafe Jev as the first done-checker
```

### Speed

Parachute streams the model's reply and runs each step of a segment as soon as that step is complete in the stream; the runtime still re-reads the screen for every step, asks before risky ones, and checks the segment's goal on a fresh read once the reply is complete. A step cut off by the token limit never runs. Other things it does to save time:

- The final check uses a fast model on the same endpoint when `PARACHUTE_CHECK_MODEL` is not set (`deepseek-v41-flash` on gateways, `claude-haiku-5-5` on the Anthropic API), and falls back to the planner if the endpoint does not serve it. `PARACHUTE_CHECK_MODEL=planner` checks with the planner.
- After a segment whose goal held, Jev is asked whether the whole task is done while the model plans the next segment. If Jev is confident, the run ends without waiting for the model to say so.
- Model and checker connections are opened when a run starts (on Android, when you start speaking).
- The maps of apps the task names are shown from the first turn, so the model can open an app and keep going in one segment.

Each can be turned off for comparisons: `PARACHUTE_STREAM=0`, `PARACHUTE_EARLY_CHECK=0`, `PARACHUTE_PREWARM=0`, `PARACHUTE_TARGET_MAPS=0`. `parachute run --json` reports `timing.first_action_ms` (start of the run to the first action) and `model_first_text_ms` (time to the first reply text of each model call).

Then:

```sh
parachute windows                       # windows the accessibility bus can see
parachute tree                          # the focused window's tree, as the model sees it
parachute run "Open the Files app and go to the Downloads folder."
parachute run "On eBay in this Chromium window, search for usb c cable and open the first result."
parachute run "In the terminal, make a new Rust project in ~/scratch/hello and run it."
parachute terminal                      # watch the agent's own terminal session
```

`parachute run` asks before risky steps when it runs in a terminal. Without a terminal it refuses them, unless you pass `--yes`.

### Launch overrides

`~/.config/parachute/launch.json` maps an app name to the command used to open it. For example, you can make the agent use a separate browser profile:

```json
{"chromium": ["chromium", "--user-data-dir=/home/me/agent-profile", "--force-renderer-accessibility"]}
```

### App maps

`~/.config/parachute/maps/*.json` adds hints for apps the model often gets wrong. Built-in maps are in `maps/`.

## Android: the agent on the phone

The app in `android/` runs the whole agent on the phone. It hosts the same Rust core through JNI and calls the model API itself, so no computer is needed after install.

```sh
./android/build.sh                       # needs JDK 17+, the Android SDK and NDK, cargo-ndk
adb install -r android/app/build/outputs/apk/debug/app-debug.apk
```

On the phone, open Parachute and follow the numbered steps it shows: turn on its accessibility service, enter the model settings (API kind, base URL, key, model; optionally a checker model, a TypeSafe Jev key and an ElevenLabs key), and allow the microphone. Keys are sealed with a key in the Android Keystore. Then type a task and press Run, or press Speak and say it.

- Speech uses the phone's own recognizer (on-device when available) and text-to-speech. With an ElevenLabs key it uses Scribe and Flash instead.
- While a task runs, a red Stop chip sits over the status bar and the notification has a Stop action. Stop ends the run within one step.
- Before a risky step (Call, Send, Buy, Pay, Delete...) the app asks on screen. No answer means no.
- Each run logs where the time went (speech end to text, each model call, actions, first spoken word) to logcat under `Parachute` and to `files/runs.jsonl`.
- Plain `http://` base URLs are accepted only for hosts on your own network (private, tailnet and loopback addresses, `.local`, `.ts.net`). Everything else needs `https://`.

To reach a model gateway on your computer's network from a phone on USB, forward a port on the computer and reverse it to the phone, then use `http://127.0.0.1:8317` as the base URL:

```sh
socat TCP-LISTEN:8317,bind=127.0.0.1,fork,reuseaddr TCP:GATEWAY_HOST:8317 &
adb reverse tcp:8317 tcp:8317
```

Debug builds also take test commands over adb; see `android/app/src/debug/java/dev/parachute/android/DebugReceiver.kt`.

## Talk to it

`parachute listen` takes the task by voice and answers aloud: press a key, speak,
hear "On it.", then the result.

```sh
export SPEECH_BASE_URL=http://127.0.0.1:8000   # an OpenAI-compatible speech server, or:
export ELEVENLABS_API_KEY=...                  # ElevenLabs Scribe and Flash
parachute listen --once                        # speak; it stops when you stop talking
parachute listen --audio command.wav           # the same, from a WAV file
```

Building with voice needs the ALSA headers (`alsa-lib`; `libasound2-dev` on Debian and Ubuntu).
Key bindings for Omarchy and plain Hyprland, and every setting, are in [docs/omarchy.md](docs/omarchy.md).

## Settings and the desktop

Settings live in `~/.config/parachute/config.toml` and `secrets.toml` (API keys, mode 0600); environment variables override them.

```sh
parachute config set model.name gpt-6.1-terra   # checked, comments kept
parachute config show                           # the values in use and where they come from
parachute settings                              # the Settings window
parachute setup bar                             # the top-bar item (Omarchy shell plugin or Waybar)
parachute setup bindings                        # the Hyprland keys from [keys]
```

Each `setup` command shows a diff, asks, keeps a backup and has `--remove`. To let a coding agent do it, tell it "set up Parachute for me" and point it at [docs/configure-with-an-agent.md](docs/configure-with-an-agent.md) (or [llms.txt](llms.txt)): the full config schema, written for agents.

## Use from other agents

`parachute mcp` serves Parachute over MCP on stdio, so Claude Code, Codex or any MCP client can use it. Add it to Claude Code with:

```sh
claude mcp add parachute -- parachute mcp
```

Or, for another client, add this to its MCP config:

```json
{"mcpServers": {"parachute": {"command": "parachute", "args": ["mcp"]}}}
```

Tools:

| Tool | What it does |
|---|---|
| `observe` | The active window (or `app`'s window) as Parachute's model sees it, plus the other windows. Same as `parachute tree`. |
| `windows` | The window list (apps on Android). Same as `parachute windows`. |
| `run_program` | Runs a JSON program and reports ok or the failure. Same as `parachute do`. |
| `run_task` | Runs Parachute's own agent loop on a task, with the model set by the `PARACHUTE_*` variables. Same as `parachute run --json`. |

Every tool takes an optional `platform` (`linux` or `android`); the default comes from `--platform` (and `--serial`), e.g. `parachute --platform android mcp`. Risky steps are refused unless the server was started with `parachute mcp --yes`, and the result says what was refused. One tool call runs at a time.

## Licence

Apache-2.0. Third-party code is listed in `NOTICE`.
