# Parachute

An open-source alternative to OpenAI Skydive for Linux and Android. You give it a task in plain words, by voice or text, and it does the task in your apps.

![The pill while Parachute opens an app on Omarchy](docs/images/omarchy-pill-working.png)

Parachute reads apps through their accessibility tree, not screenshots. A model writes a short program (click this, type that, wait until this holds). Parachute runs it locally and checks every step against a fresh read of the screen. It asks you before anything risky, such as Buy, Pay, Send, Call, Delete or a shell command that changes the system. When the work is done, an independent check decides whether the task is really done.

Status: early. Omarchy (Hyprland) is the first-class desktop. GNOME works too. Android runs on the phone itself, with voice.

## Install

**Omarchy and other Linux desktops** (x86_64 or arm64, glibc 2.39 or newer):

```sh
curl -fsSL https://raw.githubusercontent.com/mutex-solutions/parachute/main/install.sh | sh
```

Then follow [Getting started on Omarchy](docs/getting-started-omarchy.md).

**Android** (11 or newer): download `parachute-<version>.apk` from the [releases page](https://github.com/mutex-solutions/parachute/releases) and open it on the phone. Then follow [Getting started on Android](docs/getting-started-android.md).

**Arch (AUR):** a `parachute-bin` package is prepared in `packaging/aur/` (not published yet).

## Quick start (Linux)

```sh
parachute doctor                                  # what works and what is missing; no model needed
parachute demo                                    # watch it act on this desktop; no model needed
parachute config set model.provider openai        # or anthropic
parachute config set model.name gpt-6.1-terra
parachute config set secrets.api_key sk-...
parachute run --ui "Open the Files app and go to the Downloads folder."
parachute setup bindings                          # SUPER + ALT + P opens the assistant
```

Any Anthropic Messages or OpenAI chat-completions endpoint works, including local models.

## Documentation

| | |
|---|---|
| [Getting started on Omarchy](docs/getting-started-omarchy.md) | Install, first run, key binding, bar item, Settings, models and keys, voice, plan check, self-test, troubleshooting, uninstall. |
| [Getting started on Android](docs/getting-started-android.md) | APK install, welcome steps, assistant role, Quick Settings tile, settings, permissions, privacy. |
| [Configuration reference](docs/configuration.md) | Every key, its default and its meaning. |
| [Configure Parachute with an agent](docs/configure-with-an-agent.md) | Tell your coding agent "set up Parachute for me" and point it here. Also: [llms.txt](llms.txt). |
| [Use Parachute from other agents](docs/mcp.md) | `parachute mcp`: Parachute as an MCP server for Claude Code, Codex and others. |
| [How it works](docs/how-it-works.md) | The core harness, from a spoken task to the done-check. |
| [Measure real tasks](docs/eval.md) | `scripts/eval.sh`: 31 everyday tasks on Omarchy and Android, each checked independently of the agent. |
| [FAQ](docs/faq.md) | Models, cost, privacy, safety, which apps work. |
| [All docs](docs/README.md) | The full index. |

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

## Build from source

```sh
cargo build --release          # or: ./install.sh --from-source
./android/build.sh             # the Android app; needs JDK 17+, the Android SDK and NDK, cargo-ndk
```

Linux needs `at-spi2-core` and `tmux` at run time, and the ALSA headers to build (`alsa-lib`; `libasound2-dev` on Debian and Ubuntu). The Settings window needs GTK 4 and libadwaita.

| Crate | What it is |
|---|---|
| `parachute-core` | Shared by every platform: the program language and runtime, the agent loop, model clients, prompts, app maps, safety policy and done-checkers. |
| `parachute-android` + `android/` | The Android platform and app: accessibility service, on-device agent with voice, or driven from a computer over ADB. |
| `parachute-linux` | The Linux platform: AT-SPI accessibility, Hyprland IPC, keyboard input, app launching, and the agent's own terminal (tmux). |
| `parachute-voice` | Microphone, endpointing, speech-to-text and text-to-speech backends, playback. |
| `parachute-overlay` | What you see on Omarchy / Hyprland: the pill, the screen-edge glow and the marks where it acts. |
| `parachute-config` | The settings files and their schema. |
| `parachute-settings` | The Settings window. |
| `parachute` | The `parachute` command. |

See [CONTRIBUTING.md](CONTRIBUTING.md) and [docs/releasing.md](docs/releasing.md).

## Licence

Apache-2.0. Third-party code is listed in `NOTICE`.
