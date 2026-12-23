<p align="center">
  <img src="docs/images/readme/logo.svg" alt="Parachute" width="84">
</p>

<h1 align="center">Parachute</h1>

<p align="center">
  <b>The open-source alternative to OpenAI Skydive, for Linux and Android.</b><br>
  Say or type a task in plain words, and Parachute does it in your apps.<br>
  It uses the model you choose, and on Android it runs on the phone itself.
</p>

<p align="center">
  <a href="https://github.com/mutex-solutions/parachute/releases/latest"><img src="https://img.shields.io/github/v/release/mutex-solutions/parachute" alt="Release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-blue" alt="License: Apache-2.0"></a>
  <a href="https://github.com/mutex-solutions/parachute/actions/workflows/ci.yml"><img src="https://github.com/mutex-solutions/parachute/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <img src="https://img.shields.io/badge/made%20with-Rust-b7410e?logo=rust&logoColor=white" alt="Made with Rust">
</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="https://mutex.solutions/docs/parachute/start/omarchy/">Omarchy guide</a> ·
  <a href="https://mutex.solutions/docs/parachute/start/android/">Android guide</a> ·
  <a href="https://mutex.solutions/docs/parachute/">Docs</a> ·
  <a href="https://mutex.solutions/docs/parachute/faq/">FAQ</a> ·
  <a href="https://github.com/mutex-solutions/parachute/releases">Releases</a>
</p>

<p align="center">
  <a href="https://mutex.solutions/docs/parachute/start/omarchy/"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/readme/platforms/omarchy-dark.svg"><img src="docs/images/readme/platforms/omarchy-light.svg" alt="Omarchy: Hyprland, install script" width="170"></picture></a>
  <a href="https://mutex.solutions/docs/parachute/start/omarchy/"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/readme/platforms/linux-dark.svg"><img src="docs/images/readme/platforms/linux-light.svg" alt="Linux: GNOME and more" width="170"></picture></a>
  <a href="https://mutex.solutions/docs/parachute/start/android/"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/readme/platforms/android-dark.svg"><img src="docs/images/readme/platforms/android-light.svg" alt="Android: 11 or newer, APK" width="170"></picture></a>
</p>

<p align="center">
  <img src="docs/images/readme/hero-omarchy.gif" alt="On Omarchy: the pill at the top hears a spoken task, opens the Files app and goes to Pictures, then says Done" width="72%">
  <img src="docs/images/readme/hero-android.gif" alt="On Android: the pill hears &quot;Open Settings and turn on Dark theme&quot; and does it on the phone" width="20%">
</p>

<p align="center">
  <sub>Raw screen recordings of Parachute 0.3.0 on Omarchy and on Android: not sped up, no effects.<br>
  If Parachute is useful to you, <a href="https://github.com/mutex-solutions/parachute/stargazers">a star</a> helps others find it.</sub>
</p>

## What it is

Parachute is a voice agent for your screen. Press a key (or tap the tile on the phone), say what you want, and a
small pill at the top of the screen shows it listening, thinking, working and done. You can stop it at any time.

It is for people on Omarchy, other Linux desktops and Android, where OpenAI Skydive does not run, and for anyone
who wants to choose the model and read the code.

## Install

**Omarchy and other Linux desktops** (x86_64 or arm64, glibc 2.39 or newer):

```sh
curl -fsSL https://raw.githubusercontent.com/mutex-solutions/parachute/main/install.sh | sh
parachute doctor && parachute demo   # check the desktop and watch it act; no model needed
```

Then follow [Getting started on Omarchy](https://mutex.solutions/docs/parachute/start/omarchy/).

**Android** (11 or newer): download
`parachute-X.Y.Z.apk` from the [latest release](https://github.com/mutex-solutions/parachute/releases/latest)
and open it on the phone. The app walks you through the rest;
[Getting started on Android](https://mutex.solutions/docs/parachute/start/android/) has every step.

**Arch (AUR):** a `parachute-bin` package is prepared in `packaging/aur/` (not published yet).

## Quick start (Linux)

```sh
parachute settings                                # paste your key, press "Save and test"
parachute run --ui "Open the Files app and go to the Downloads folder."
parachute setup bindings                          # SUPER + ALT + P opens the assistant
```

Any Anthropic Messages or OpenAI chat-completions endpoint works, including local models. You can also tell your
coding agent "set up Parachute for me" and point it at
[Configure Parachute with an agent](https://mutex.solutions/docs/parachute/agents/configure-with-an-agent/).

## What you get

### A pill that shows what it is doing

The pill sits at the top, over your apps. It shows what Parachute heard, the step it is on, and a Stop button.
While it works, the screen edge glows and a mark shows where it clicks and types.

<p align="center">
  <img src="docs/images/pill-listening.png" alt="The pill while listening" width="49%">
  <img src="docs/images/pill-working.png" alt="The pill while working, with the step and Stop" width="49%">
</p>

### It asks before anything risky

Buy, Pay, Send, Call, Delete, or a shell command that changes the system: Parachute stops and asks in the pill.
With the plan check on, it also shows its plan before it starts. When you started it by voice, it asks aloud
too ("Send it?"), and you can just say yes or no: only a clear, clearly heard yes counts, and no answer means no.
Payments and money transfers always need a tap on the pill. What looks private is shown there and not read out.

<p align="center">
  <img src="docs/images/pill-approval.png" alt="The pill asking for approval before a risky step" width="49%">
  <img src="docs/images/pill-plan-check.png" alt="The plan check: the plan, with Cancel and Start" width="49%">
</p>

### On the phone, with no computer

The Android app is the whole agent: voice, model calls and actions run on the phone. Start it from the
assistant gesture, the Quick Settings tile or a long-press on the app icon.

<p align="center">
  <img src="docs/images/android-home.png" alt="The Android app's home screen" width="24%">
  <img src="docs/images/android-working.png" alt="The pill working over an app on Android" width="24%">
  <img src="docs/images/android-approval.png" alt="An approval question on Android" width="24%">
  <img src="docs/images/android-tile.png" alt="The pill listening over the phone's home screen" width="24%">
</p>

### Your model, your keys

One setup screen on both platforms: paste a key, and Parachute finds the provider's models and picks one. For
speech it starts with what the device has: the phone's own speech recognition and voice, or the dictation tool
Omarchy uses. ElevenLabs, your own speech server and TypeSafe Jev (it double-checks that a task is done) are
optional. On a fresh Omarchy voice out is off: questions and answers are shown, not spoken, until you choose one.
**Save and test** says what works and what to fix; `parachute setup check` does the same in a terminal.

Use any Anthropic Messages or OpenAI-compatible endpoint, including a local one. Every key is in the [configuration reference](https://mutex.solutions/docs/parachute/reference/configuration/).

### A self-test that needs no AI

`parachute doctor` checks the desktop and `parachute demo` runs fixed programs against real apps, so you can
see that everything works before you add a model. The Android app has its own self-test on the home screen.

### Other agents can use it

`parachute mcp` serves Parachute as an [MCP server](https://mutex.solutions/docs/parachute/agents/mcp/), so Claude Code, Codex and others can read the
screen and act through it.

## How it works

```mermaid
flowchart LR
  Y["You<br/>voice or text"] --> M["Model<br/>writes a short program"]
  V["The screen<br/>accessibility tree"] --> M
  M --> R["Parachute runs it locally<br/>and checks every step"]
  R -- "risky step" --> A["Asks you first"]
  R --> D["Independent done-check"]
  D -- "not done" --> M
  D -- "done" --> Y
```

Parachute reads apps through their accessibility tree, not screenshots. A model writes a short program (click
this, type that, wait until this holds). Parachute runs it locally and checks every step against a fresh read of
the screen. When the work is done, an independent check decides whether the task is really done. More in
[how it works](https://mutex.solutions/docs/parachute/concepts/how-it-works/).

## Documentation

| | |
|---|---|
| Start | [Getting started on Omarchy](https://mutex.solutions/docs/parachute/start/omarchy/), [getting started on Android](https://mutex.solutions/docs/parachute/start/android/), [FAQ](https://mutex.solutions/docs/parachute/faq/) |
| Use | [Talk to Parachute on Omarchy](https://mutex.solutions/docs/parachute/use/talk-on-omarchy/), [the overlay](https://mutex.solutions/docs/parachute/use/the-pill/), [turn detection and plan check](https://mutex.solutions/docs/parachute/use/turn-detection-and-plan-check/) |
| Configure | [Configure with an agent](https://mutex.solutions/docs/parachute/agents/configure-with-an-agent/), [llms.txt](llms.txt) |
| Agents | [Use Parachute from other agents (MCP)](https://mutex.solutions/docs/parachute/agents/mcp/) |
| Reference | [CLI](docs/reference/cli.md), [configuration](docs/reference/configuration.md), [MCP tools](docs/reference/mcp-tools.md) |
| Inside | [How it works](https://mutex.solutions/docs/parachute/concepts/how-it-works/), [measuring real tasks](https://mutex.solutions/docs/parachute/concepts/eval/), [releasing](docs/maintainers/releasing.md) |

All user docs: <https://mutex.solutions/docs/parachute/>. What stays in this repository: [docs/](docs/README.md).

## Parachute and OpenAI Skydive

OpenAI Skydive is a voice agent for the Mac that is part of a ChatGPT plan. Parachute does the same kind of work on the platforms Skydive does not cover.

| | Parachute | OpenAI Skydive |
|---|---|---|
| Platforms | Linux (Omarchy/Hyprland first, GNOME) and Android | macOS |
| On the phone | Runs on the phone itself, no computer needed | No |
| Models | Any Anthropic Messages or OpenAI-compatible endpoint, including local ones | OpenAI's, with a ChatGPT plan |
| How it sees apps | The accessibility tree, read fresh before every step | Screen recording |
| Before risky steps | Asks first when it recognises one (Buy, Pay, Send, Call, Delete, system-changing shell commands) | Reviews some actions and can ask you to approve |
| After the task | An independent check that the task is really done | Not documented |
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

## Contributing

Issues and pull requests are welcome. Start with [CONTRIBUTING.md](CONTRIBUTING.md), then
[how it works](https://mutex.solutions/docs/parachute/concepts/how-it-works/) and [releasing](docs/maintainers/releasing.md).

## Security

Report a vulnerability in private with GitHub's
[Report a vulnerability](https://github.com/mutex-solutions/parachute/security/advisories/new) form, as the
[security policy](SECURITY.md) describes. Please do not open a public issue for one.

## License

[Apache License 2.0](LICENSE). Third-party code is listed in [NOTICE](NOTICE).

Parachute is made by [Mutex Solutions](https://mutex.solutions). It is not affiliated with OpenAI.
