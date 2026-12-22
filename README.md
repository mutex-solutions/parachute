# Parachute

An open-source alternative to OpenAI Skydive for Linux and Android. You give it a task in plain words, by voice or text, and it does the task in your apps.

Parachute reads apps through their accessibility tree, not screenshots. A model writes a short program (click this, type that, wait until this holds). Parachute runs it locally and checks every step against a fresh read of the screen. It asks you before anything risky, such as Buy, Pay, Send, Call, Delete or a shell command that changes the system.

Status: early. Omarchy (Hyprland) is the first-class desktop. GNOME works too. Android runs on the phone itself, with voice.

## Layout

| Crate | What it is |
|---|---|
| `parachute-core` | Shared by every platform: the program language and runtime, the agent loop, model clients, prompts, app maps, safety policy and done-checkers. |
| `parachute-android` + `android/` | The Android platform and app: accessibility service, on-device agent with voice, or driven from a computer over ADB. |
| `parachute-linux` | The Linux platform: AT-SPI accessibility, Hyprland IPC, keyboard input, app launching, and the agent's own terminal (tmux). |
| `parachute-voice` | Microphone, endpointing, speech-to-text and text-to-speech backends, playback. |
| `parachute-overlay` | What you see on Omarchy / Hyprland: the pill at the top of the screen, the glow around the screen edge while the agent is in charge, and the marks where it acts. |
| `parachute` | The `parachute` command. |

How the pieces work together, from a spoken task to the done-check, is in [docs/how-it-works.md](docs/how-it-works.md).

## Parachute and OpenAI Skydive

OpenAI Skydive is a voice agent for the Mac that is part of a ChatGPT plan. Parachute does the same kind of work on the platforms Skydive does not cover.

| | Parachute | OpenAI Skydive |
|---|---|---|
| Platforms | Linux (Omarchy/Hyprland first, GNOME) and Android | macOS |
| On the phone | Runs on the phone itself, no computer needed | — |
| Models | Any Anthropic Messages or OpenAI-compatible endpoint, including local ones | OpenAI's, with a ChatGPT plan |
| How it sees apps | The accessibility tree, read fresh before every step | Screen recording |
| Before risky steps | Asks you first (Buy, Pay, Send, Call, Delete, system-changing shell commands) | — |
| After the task | An independent check that the task is really done | — |
| Source | Open, Apache-2.0 | Closed |

Parachute is not affiliated with OpenAI. Skydive is OpenAI's product; the comparison describes public behaviour at the time of writing.

## Install

**Omarchy and other Linux desktops** (x86_64 or arm64, glibc 2.39 or newer):

```sh
curl -fsSL https://raw.githubusercontent.com/mutex-solutions/parachute/main/install.sh | sh
```

The installer downloads the latest release, checks its SHA256, and puts `parachute` in `~/.local/bin`. It creates `~/.config/parachute/env` for your keys (private, never overwritten) and the `parachute-listen` wrapper for key bindings. It then offers, and asks before each one: installing missing packages (`tmux`, `at-spi2-core`, `alsa-lib`; on Omarchy with `omarchy-pkg-add`), giving your user access to `/dev/uinput` (needed to press keys on Hyprland; one udev rule and a group, with sudo), and adding the voice keys to your Hyprland config (it shows the diff first; the keys live in a file of their own). Every root command is printed before it runs.

| Option | Does |
|---|---|
| `--yes` | Answer yes to every question. |
| `--version v0.1.0` | Install that release. |
| `--from-source` | Build with `cargo` instead of downloading. |
| `--uninstall` | Remove what the installer added. Your settings stay; add `--purge` to remove them too. |
| `--no-packages`, `--no-uinput`, `--no-bindings` | Skip that part. |

Pass options after `sh -s --`, for example `curl -fsSL .../install.sh | sh -s -- --uninstall`.

**Android** (11 or newer): download `parachute-<version>.apk` from the [releases page](https://github.com/mutex-solutions/parachute/releases) and open it on the phone, or `adb install -r parachute-<version>.apk`. See [Android](#android-the-agent-on-the-phone) below.

**Arch (AUR):** a `parachute-bin` package is prepared in `packaging/aur/` (not published yet).

How releases are made: [docs/releasing.md](docs/releasing.md).

## Check your setup

Two commands need no model and spend nothing:

```sh
parachute doctor     # what works, what is missing, and the fix for each problem
parachute demo       # fixed programs that act on your desktop, to prove it works here
```

`parachute doctor` prints one line per check (`✓` works, `!` warning, `✗` broken, `-` not set up) and exits non-zero when something is broken. `--json` prints the same for scripts. It checks:

- the settings file, and the desktop (Hyprland or GNOME);
- the accessibility bus (AT-SPI) and how many windows are visible on it;
- the keyboard route (`/dev/uinput`, or GNOME's remote desktop), with the exact commands to fix it;
- `tmux`; a running Chromium or Chrome without `--force-renderer-accessibility`; microphones;
- the model settings and, when they are set, whether the endpoint answers and accepts the key (a `GET` of the model list);
- TypeSafe, the speech server and ElevenLabs, when they are set up.

```
✓ desktop        Hyprland on Omarchy
✓ keyboard       keys are sent with uinput
✗ model          not set up: no model key: set PARACHUTE_API_KEY ...
                 fix: set PARACHUTE_API (anthropic or openai), PARACHUTE_API_KEY, PARACHUTE_MODEL ... in ~/.config/parachute/env
```

`parachute demo` (also `parachute selftest`) runs four steps and prints what each did, `✓` or `✗`, and the time:

1. `terminal`: runs an `echo` in the agent's own tmux session and waits until the computed text shows in the output.
2. `app`: opens an app (GNOME Files, or Document Viewer on Omarchy), waits for its window, reads its tree, and closes it.
3. `keyboard`: opens a terminal window of its own, types a command into it with the virtual keyboard, reads the result, and closes it.
4. `voice`: says "Parachute is ready." when a speech backend is set up.

It only types into and closes windows it opened itself, and checks that its own window has the focus before every key press. Steps 2 and 3 use Hyprland to know which window is theirs; on other desktops step 2 only reads the active window and step 3 is skipped. `--skip app` (or `terminal`, `keyboard`, `voice`) leaves a step out.

Omarchy 4's own Files and Calculator (Folio, Omacalc) put nothing on the accessibility bus, so Parachute cannot read them; GNOME apps, Chromium with the flag, LibreOffice and most GTK and Qt apps work.

## Build from source

```sh
cargo build --release          # or: ./install.sh --from-source
```

Linux needs `at-spi2-core` (installed on GNOME and Omarchy) and `tmux` for terminal tasks. For keyboard input on Hyprland, your user must be able to write `/dev/uinput` (group `uinput` or `input`); `parachute doctor` shows the fix. On GNOME Wayland no setup is needed.

Chromium and Chrome expose web pages to accessibility only when started with `--force-renderer-accessibility`.

## Try it

Set a model. Any Anthropic Messages or OpenAI chat-completions endpoint works. Put the settings in `~/.config/parachute/env` (the installer creates it), or export them:

```sh
PARACHUTE_API=anthropic          # or openai
PARACHUTE_API_KEY=...
PARACHUTE_MODEL=...              # e.g. a Claude or GPT model id
PARACHUTE_BASE_URL=...           # optional, for a gateway
PARACHUTE_CHECK_MODEL=...        # optional, the model for the final "is it done?" check (see below)
TYPESAFE_API_KEY=...             # optional, TypeSafe Jev as the first done-checker
```

`parachute` reads `~/.config/parachute/env` at start: plain `NAME=value` lines, and a variable that is already in the environment wins. `PARACHUTE_ENV_FILE` names another file; set it to nothing to read none.

### Speed

Parachute streams the model's reply and runs each step of a segment as soon as that step is complete in the stream; the runtime still re-reads the screen for every step, asks before risky ones, and checks the segment's goal on a fresh read once the reply is complete. A step cut off by the token limit never runs. Other things it does to save time:

- The final check uses a fast model on the same endpoint when `PARACHUTE_CHECK_MODEL` is not set (`deepseek-v41-flash` on gateways, `claude-haiku-5-5` on the Anthropic API), and falls back to the planner if the endpoint does not serve it. `PARACHUTE_CHECK_MODEL=planner` checks with the planner.
- After a segment whose goal held, Jev is asked whether the whole task is done while the model plans the next segment. If Jev is confident, the run ends without waiting for the model to say so.
- Model and checker connections are opened when a run starts (on Android, when you start speaking).
- The maps of apps the task names are shown from the first turn, so the model can open an app and keep going in one segment.
- An `open` step ends when the app's window is in front and readable (Hyprland; on Android when the app is up), so the model never guesses a wait for it.
- A task that starts with "Open <an installed app>" gets the app opened before the model is asked. "Open the calculator" needs no planner call at all: the checker confirms it.
- The pill says what is happening this moment ("Thinking", "Opening Files", "Waiting for Pictures", "Planning the next step") and counts the seconds of any wait longer than one.

Each can be turned off for comparisons: `PARACHUTE_STREAM=0`, `PARACHUTE_EARLY_CHECK=0`, `PARACHUTE_PREWARM=0`, `PARACHUTE_TARGET_MAPS=0`, `PARACHUTE_FAST_OPEN=0`. `parachute run --json` reports `timing.first_action_ms` (start of the run to the first action) and `model_first_text_ms` (time to the first reply text of each model call).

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
./android/build.sh release               # the release variant; signing: docs/releasing.md
```

On the phone, open Parachute and follow the welcome steps: turn on its accessibility service, enter the model settings (API kind, key, model, optionally a base URL), allow the microphone, and make Parachute the phone's digital assistant. A checker model, a TypeSafe Jev key, an ElevenLabs key, turn detection (Patient, Normal, Fast), plan-check and the look are in Settings. Keys are sealed with a key in the Android Keystore.

Open the assistant with a long press on the power button or a swipe from a bottom corner (as the digital assistant), with the Parachute tile in Quick Settings, the Talk shortcut on the app icon, or the button in the app. A pill stays on top of every app until you close it: say what you want, and when the task is done it listens for the next one. Talking while it speaks stops the speech. You can also type a task in the app.

Self-test (in the app, no model or key needed) checks the core, the accessibility service, the microphone, speaking, hearing, and a fixed program that opens Settings and goes Home.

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
parachute listen                               # stays open: talk again after each task, say "stop" to stop
```

It waits longer when your words are unfinished ("open the calculator and compute ...") and
answers sooner after a whole sentence; `PARACHUTE_TURN=patient|normal|fast` tunes it. Begin a
request with "plan first" (or set `PARACHUTE_PLAN_CHECK=on`) and it says what it will do and
waits for your yes. Both are described in [docs/voice-turns.md](docs/voice-turns.md).

Building with voice needs the ALSA headers (`alsa-lib`; `libasound2-dev` on Debian and Ubuntu).
Key bindings for Omarchy and plain Hyprland, and every setting, are in [docs/omarchy.md](docs/omarchy.md).

## See it work (Omarchy / Hyprland)

A pill at the top of the screen shows what Parachute is doing: listening, the plan,
the current step, a question before anything risky, the result. While it is in charge
the screen edge glows, every click leaves a mark, and Esc or the Stop button ends it.

```sh
parachute overlay --demo          # every state, no model and no microphone
parachute run --ui "Open LibreOffice Writer and type: hello"
parachute assistant toggle        # bind this to one key: open the assistant, press again to close
```

It follows your Omarchy theme, lets clicks through everywhere but the pill, and the agent
never reads it as a window. Details: [docs/overlay.md](docs/overlay.md).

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
