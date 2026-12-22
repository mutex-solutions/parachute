# FAQ

## What is Parachute?

A voice assistant that does tasks in your apps. You say or type what you want; it reads
the screen, clicks and types for you, checks the result and tells you. It runs on Linux
(Omarchy and Hyprland first, GNOME too) and on Android. It is open source (Apache-2.0).

## How is it different from OpenAI Skydive?

Skydive is OpenAI's voice agent for the Mac and is part of a ChatGPT plan. Parachute does
the same kind of work on Linux and Android, with any model you choose, and its source is
open. It reads apps through the accessibility tree instead of recording the screen, asks
before risky steps, and checks independently that the task is really done. Parachute is
not affiliated with OpenAI.

## Which models work?

Any endpoint that speaks the Anthropic Messages API or the OpenAI chat-completions API:
Anthropic, OpenAI, OpenRouter, LiteLLM, vLLM, llama.cpp, Ollama. Set it with
`model.provider`, `model.base_url` and `model.name` ([configuration](configuration.md)),
or in the Android app under Settings → Model.

## Can it run fully offline?

On Linux, yes: use a local model (for example Ollama) and a local speech server (for
example speaches). Nothing then leaves your computer. On Android the model is called over
the network, but it can be a server on your own network.

How well it works depends on the model. Small local models plan worse than large hosted
ones.

## What does it cost?

Parachute is free. You pay your model provider for the tokens. A simple task is one to
three model calls; the run in [Getting started](getting-started-omarchy.md#5-first-run)
used 5,678 input tokens and 72 output tokens. `parachute run --json` prints the token
counts of every run.

`parachute doctor`, `parachute demo`, `parachute overlay --demo` and the Android self-test
use no model and cost nothing.

## What does it send to the model?

Your request and the window it works in, as text: one line per button, field or label,
from the accessibility tree. The text of password fields is blanked. It sends no
screenshots. With a TypeSafe Jev key, the task and the screen text also go to TypeSafe for
the done-check. There is no Parachute account, no Parachute server and no telemetry.

## Is it safe to let it click around?

It can make mistakes, like any agent. Three things limit the damage:

- **It asks first** before Buy, Pay, Send, Post, Call, Delete, Install, and shell commands
  that change the system. These rules are in Parachute's code, not in the model's prompt,
  so the model cannot skip them. No answer means no.
- **You can always stop it:** Esc, the red button on the pill, `SUPER + ALT + ESCAPE`, or
  saying "stop" (Linux); the pill, the notification or the tile (Android). It stops within
  one step.
- **Plan check:** say "plan first" and it tells you what it will do and waits for your
  yes.

While it is in charge the edge of the screen glows. When the glow is gone, the computer is
yours. Details: [How it works, Safety](how-it-works.md#5-safety) and
[SECURITY.md](../SECURITY.md).

## Why does it not see my browser page?

Chromium and Chrome only expose web pages to accessibility when started with
`--force-renderer-accessibility`. Put that line in `~/.config/chromium-flags.conf` (or
`chrome-flags.conf`) and restart the browser. `parachute doctor` warns when a browser runs
without it.

## Which apps work?

Apps that describe themselves on the accessibility bus: GNOME apps, GTK and Qt apps,
LibreOffice, Chromium and Chrome with the flag, Firefox, Electron apps, and terminals
through the agent's own tmux session. Omarchy 4's own Files and Calculator (Folio,
Omacalc) expose nothing, so Parachute cannot read them. On Android, almost every app
works; games and apps that draw everything themselves do not.

`parachute windows` lists what Parachute can see, and `parachute tree` shows the focused
window the way the model sees it.

## How do I know the task was really done?

After the work an independent checker looks at a fresh read of the screen and answers
confirmed, not done, or uncertain. Parachute says "Done." only when the check confirms.
The checker is a second, fast model, and TypeSafe Jev first when you set its key. See
[Done-checking](how-it-works.md#6-done-checking).

## Does it need a wake word? Is the microphone always on?

There is no wake word. You open it with a key (Linux), or the power button, the tile or
the app (Android). The microphone is on only while the pill is open, and off when you
close it.

## It cuts me off, or waits too long. Can I tune that?

Yes. Linux: `parachute config set turn.preset patient` (or `fast`). Android: Settings →
Turn detection. Parachute also judges from your words whether a request sounds finished
("open the clock and ..." waits for the rest). See [voice-turns.md](voice-turns.md).

## Which languages does it understand?

That depends on the speech backend. Set `voice.stt_language` on Linux, or leave it empty
to detect. On Android the phone's recogniser uses the phone's language. The pill and the
spoken phrases ("On it.", "Done.") are English.

## Can other agents use Parachute?

Yes. `parachute mcp` serves it over MCP, so Claude Code, Codex and other MCP clients can
read the screen and run tasks. See [mcp.md](mcp.md).

## Can an AI agent set it up for me?

Yes. Give your coding agent the prompt at the top of
[configure-with-an-agent.md](configure-with-an-agent.md). The page lists every key and
how to verify the result.

## Where are my settings and keys?

Linux: `~/.config/parachute/config.toml` and `~/.config/parachute/secrets.toml` (keys
only, mode 0600). Android: inside the app; keys are encrypted with the Android Keystore.

## How do I update?

Linux: run the install command again. It replaces the programs and keeps your settings.
Android: install the newer APK over the old one.

## How do I remove it?

Linux: [Uninstall](getting-started-omarchy.md#12-uninstall). Android: uninstall the app.

## Something does not work. Where do I look?

Run `parachute doctor` (Linux) or the self-test in the app (Android). Then see the
troubleshooting tables for [Omarchy](getting-started-omarchy.md#11-troubleshooting) and
[Android](getting-started-android.md#9-troubleshooting). If that does not help, open an
issue at <https://github.com/mutex-solutions/parachute/issues>.
