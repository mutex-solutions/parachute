# Getting started on Omarchy

This page takes you from nothing to a working voice assistant on Omarchy (Hyprland). It
takes about ten minutes. The commands here were run on Omarchy 4; this page is for Parachute 0.3.0.

Other Linux desktops: the same steps work on plain Hyprland and on GNOME. The bar item and
the key bindings are for Hyprland only.

You need:

- Omarchy, or another Linux desktop with glibc 2.39 or newer (x86_64 or arm64);
- a model: an API key for Anthropic, OpenAI or any OpenAI-compatible server, or a local
  model (Ollama, llama.cpp, vLLM);
- for voice: a dictation tool Omarchy installs (Superwhisper, Voxtype or Hex), a speech
  server on your network, or an ElevenLabs key. Voice is optional;
  you can type tasks.

## 1. Install

```sh
curl -fsSL https://raw.githubusercontent.com/mutex-solutions/parachute/main/install.sh | sh
```

The installer:

1. downloads the latest release and checks its SHA256;
2. puts `parachute` and `parachute-settings` in `~/.local/bin`;
3. asks before each of these: installing missing packages (`tmux`, `at-spi2-core`,
   `alsa-lib`; on Omarchy with `omarchy-pkg-add`), giving your user access to
   `/dev/uinput` (needed to press keys on Hyprland; needs sudo, and every root command is
   printed first; this puts you in group `input`, which can read every keyboard, so any
   program running as you could log what you type), and adding the key bindings to
   Hyprland (it shows the diff first);
4. runs `parachute doctor` and prints what to do next.

```console
== Getting parachute
  ok: SHA256 verified: parachute-0.3.0-x86_64-linux.tar.gz
  ok: installed /home/me/.local/bin/parachute (parachute 0.3.0)
  ok: installed /home/me/.local/bin/parachute-settings (the Settings window: parachute settings)
...
== Keyboard (/dev/uinput)
  ok: you can write /dev/uinput: Parachute can type keys
```

Options go after `sh -s --`:

| Option | Does |
|---|---|
| `--yes` | Answer yes to every question. |
| `--version v0.3.0` | Install that release. |
| `--from-source` | Build with `cargo` instead of downloading. |
| `--no-packages`, `--no-uinput`, `--no-bindings` | Skip that part. |
| `--uninstall` | Remove what the installer added (see [Uninstall](#12-uninstall)). |

For example: `curl -fsSL .../install.sh | sh -s -- --yes --no-bindings`.

If the installer says `~/.local/bin` is not on your `PATH`, add the line it prints to your
shell profile and open a new terminal.

## 2. Check the desktop (no model needed)

```sh
parachute doctor
```

One line per check: `✓` works, `!` worth a look, `✗` broken, `–` not set up. Under a
problem it prints the fix. On a fresh install only the model is missing:

```text
$ parachute doctor
  Parachute 0.3.0 · setup check

  ✓ Desktop         Hyprland on Omarchy
  ✓ Screen reading  Ready. 5 windows can be read.
  ✓ Keyboard        Ready, through uinput.
  ✓ Terminal        Ready, in tmux.
  – Browser         Not running. For tasks on web pages, start it with
                    --force-renderer-accessibility.
  ✓ Microphone      1 found: HD-Audio Generic.
  ✗ Model           No model is set up.
                    → Open Settings and add your key, or do it here:
                      parachute config set model.provider anthropic   # or openai
                      parachute config set secrets.api_key YOUR_KEY
  – TypeSafe Jev    Off. Optional, recommended: it double-checks that a task is done.
  – Voice           Off. Choose how Parachute hears you in Settings → Setup.

  5 of 6 passed · 1 to fix · 3 not set up
  Fix the lines marked ✗, then run parachute doctor again.
```

It exits non-zero while something is broken. `parachute doctor --json` prints the same for
scripts.

## 3. Self-test (no model needed)

```sh
parachute demo
```

`parachute demo` (also `parachute selftest`) proves that Parachute can read and act on
this desktop. It uses no model and costs nothing. It only touches windows it opens itself.

```text
$ parachute demo
  Parachute 0.3.0 · self-test
  No AI is used. It only touches windows it opens itself.

  ✓ Terminal        Ran a command and read its output.  155 ms
  ✓ App             Opened Document Viewer, read its window and closed it.  923 ms
  ✓ Keyboard        Typed into a terminal and read the text back.  1.2 s
  – Voice           No voice yet. Choose one in Settings → Setup.

  3 of 3 passed · 1 not set up
  Parachute can read and act on this desktop.
```

Leave a step out with `--skip terminal|app|keyboard|voice`. To see the pill in every
state, again with no model and no microphone:

```sh
parachute overlay --demo
```

## 4. Set up the model, the voice and the checker

```sh
parachute settings
```

The window opens on **Set up Parachute**. One key is enough; everything else has a working
default.

![The setup page](images/omarchy-setup.png)

1. **Model.** Pick Anthropic, OpenAI or "Other (OpenAI-compatible)" and paste your key. The
   address is filled in for you. Parachute then asks the provider for its models, picks a
   good one and offers the rest in a list; you can also type a name. For a server of your
   own (Ollama, llama.cpp, vLLM, LiteLLM) pick "Other" and enter its address, e.g.
   `http://localhost:11434/v1`. It needs no key if the server wants none.
2. **Voice in.** The dictation tool Omarchy uses (Superwhisper, Voxtype or Hex) is found
   and chosen for you. ElevenLabs and your own speech server are the other options.
   A speech server also has a field for its key, if it wants one.
3. **Voice out.** A voice on this computer (Piper, eSpeak NG, Speech Dispatcher) when there
   is one, else ElevenLabs, your own speech server, or off.
4. **Done-checker.** The TypeSafe Jev key. Jev double-checks that a task is really done
   before Parachute says so. Optional, recommended.

Fields are saved as you type. **Save and test** tries every section with one tiny request
and shows a tick, or what to fix, beside each heading. The same test from a terminal:

```console
$ parachute setup check
✓ Model        Works · claude-sonnet-5-6 answered in 812 ms
✓ Voice in     Works · Superwhisper is running
- Voice out    Off · answers are shown, not spoken
- Done-checker Not set · Parachute works without it
```

### The same from a terminal

```sh
# Anthropic
parachute config set model.provider anthropic
parachute config set model.name claude-sonnet-5-6
parachute config set secrets.api_key       # asks for the key; it is not shown
```

```sh
# OpenAI, or any OpenAI-compatible server (OpenRouter, LiteLLM, vLLM, llama.cpp)
parachute config set model.provider openai
parachute config set model.base_url https://api.openai.com/v1
parachute config set model.name gpt-6.1-terra
parachute config set secrets.api_key       # asks for the key; it is not shown
```

```sh
# A local model with Ollama (no key needed)
parachute config set model.provider openai
parachute config set model.base_url http://localhost:11434/v1
parachute config set model.name qwen4:35b
```

Do not put a real key on the command line: it would stay in your shell history. A script can
pipe it in: `parachute config set secrets.api_key < key-file`.

Then add the done-checker and check:

```sh
parachute config set secrets.typesafe_api_key   # the done-checker, optional
parachute config check     # the files are valid
parachute setup check      # try the model, the voice and the checker
```

```console
  ✓ Model           gpt-6.1-terra, Anthropic API.
  ✓ Model server    127.0.0.1:18317 answers and accepts the key.  112 ms
```

`parachute doctor` also shows the model. It asks the endpoint for its list of models. It spends no tokens.

Notes:

- Settings live in `~/.config/parachute/config.toml`; API keys in `secrets.toml` next to it,
  readable only by you (mode 0600). Every key is in the
  [configuration reference](configuration.md).
- The installer also creates `~/.config/parachute/env`, the older format (`NAME=value`
  lines). It still works; `parachute config migrate` moves it into the two files.
- Environment variables (`PARACHUTE_MODEL`, `PARACHUTE_API_KEY`, ...) override the files. The
  window says so next to a field they decide.
- You can let a coding agent do this step: see
  [Configure Parachute with an agent](configure-with-an-agent.md).

## 5. First run

Type a task:

```sh
parachute run --ui "Open the Document Viewer app."
```

`--ui` shows the pill at the top of the screen for this one task:

![The pill while Parachute opens an app](images/omarchy-pill-working.png)

In the terminal you see each step, the model's verdict and an independent check:

```console
  open Document Viewer ok (launched org.gnome.Papers)
  -> ok: steps ran and the goal held (355 ms)
model says done: Document Viewer is open. (1573 ms model)
check (chain): Confirmed, model: The accessibility tree shows the Document Viewer window open ... (631 ms)
```

That run took 4.7 s with two model calls. More to try:

```sh
parachute run "Open the Files app and go to the Downloads folder."
parachute run "In the terminal, make a new Rust project in ~/scratch/hello and run it."
parachute windows        # the windows Parachute can see
parachute tree           # the focused window, as the model sees it
parachute terminal       # watch the agent's own terminal (a tmux session)
```

**Risky steps.** Before Buy, Pay, Send, Call, Delete, or a shell command that changes the
system, Parachute asks you. In a terminal it asks there; with the pill it asks on the
pill. With no way to ask, it refuses the step. `--yes` approves everything up front; use
it with care.

**Web pages.** Chromium and Chrome show web pages to Parachute only when they run with
`--force-renderer-accessibility`. Add that line to `~/.config/chromium-flags.conf` (or
`chrome-flags.conf`) and restart the browser.

## 6. The key binding

```sh
parachute setup bindings
```

This writes `~/.config/hypr/parachute.lua` from the `[keys]` section of your config and
adds one marked block to `~/.config/hypr/bindings.lua` that loads it. It shows the exact
diff, asks before it writes, and keeps a backup of your file.

| Key | Default | Does |
|---|---|---|
| `keys.toggle` | `SUPER + ALT + P` | Open the assistant. Press again to close it. |
| `keys.stop` | `SUPER + ALT + ESCAPE` | Stop the work, from anywhere. |
| `keys.hold` | none | Hold to talk; let go to run what you said. |

Change a key and write it again:

```sh
parachute config set keys.toggle "SUPER + CTRL + SPACE"
parachute setup conflicts      # prints keys that Hyprland already uses; nothing = all free
parachute setup bindings
```

`--dry-run` only shows the diff, `--yes` does not ask, `--remove` takes the bindings out
again, and `parachute setup status` says what is set up.

## 7. The bar item (Omarchy bar or Waybar)

```sh
parachute setup bar
```

On Omarchy 4 this adds a plugin to the Omarchy bar. With Waybar it adds a
`custom/parachute` module (`parachute setup waybar` forces the Waybar way). Same safety as
the bindings: diff, question, backup, `--remove`.

The item is Parachute's mark. It shows the state: idle, listening, thinking, working,
asking, done or error.

- Left click: Settings.
- Right click: a menu (Talk to Parachute, Stop while it works, Settings, Self-test, Help, Quit).
- Middle click: talk.

For another bar, run `parachute bar --watch` as a JSON module (`--format plain` prints
only the state word).

## 8. Voice

With a dictation tool from Omarchy (Superwhisper, Voxtype or Hex) there is nothing to do:
Parachute uses it, and the [setup page](#4-set-up-the-model-the-voice-and-the-checker) shows
which one. None installed? Open the Omarchy menu, Setup > Defaults > Dictation, or run
`omarchy default dictation voxtype`.

Another way is a speech server on your computer or network (any OpenAI-compatible one, for example
[speaches](https://github.com/speaches-ai/speaches)):

```sh
parachute config set voice.speech_base_url http://localhost:8000/v1
parachute config set voice.stt_model istupakov/parakeet-tdt-0.6b-v3-onnx
parachute config set voice.tts_model speaches-ai/Kokoro-82M-v1.0-ONNX
parachute config set voice.tts_voice af_heart
parachute config set secrets.speech_api_key         # asks; only if the server wants a key
```

Or ElevenLabs:

```sh
parachute config set voice.stt elevenlabs
parachute config set voice.tts elevenlabs
parachute config set secrets.elevenlabs_api_key     # asks for the key
```

Check it. The voice step of the self-test says one sentence aloud:

```sh
parachute doctor                                              # look at the voice lines
parachute demo --skip terminal --skip app --skip keyboard     # says "Parachute is ready."
```

Now press `SUPER + ALT + P` and talk. The pill opens at the top of the screen:

![The pill while it listens](images/pill-listening.png)

- Say what you want. It answers "On it." and starts.
- When the task is done it says the result and listens for the next request. You do not
  press anything.
- Talk while it speaks and it stops speaking and listens.
- Say "stop" or press Esc to stop the work. The pill's red button does the same.
- Press `SUPER + ALT + P` again, or the close button, to close it. The microphone is then
  off.

While Parachute is in charge the screen edge glows, and every click leaves a mark where it
acted.

![The pill while it works](images/pill-working.png)

Before a risky step the pill asks. No answer means no:

![The pill asks before it deletes](images/pill-approval.png)

Useful settings:

```sh
parachute listen --list-mics                 # your microphones
parachute config set voice.mic MV7           # pick one by (part of) its name
parachute config set turn.preset patient     # it cuts you off? wait longer. Or: fast
parachute config set voice.tts off           # no spoken answers
```

From a terminal, without the pill: `parachute listen --once` (one request) or
`parachute listen` (stays open). The full voice reference is in [omarchy.md](omarchy.md)
and [voice-turns.md](voice-turns.md).

## 9. Plan check

With the plan check on, Parachute first says and shows what it is about to do, and waits
for your yes.

![The plan on the pill, with Cancel and Start](images/pill-plan-check.png)

- For one task: begin with "plan first", for example "Plan first: clean up my Downloads
  folder." From a terminal: `parachute run --plan "..."`.
- For every task: `parachute config set assistant.plan_check true`.

Answer with the buttons, or say "yes", "no", or a change ("but do it in Firefox"). A
change makes a new plan. No answer within 30 seconds means no. In a terminal without the
pill, `parachute run --plan` asks there.

## 10. The Settings window

```sh
parachute settings
```

![The Settings window](images/omarchy-settings.png)

The setup page from step 4, every other setting, the key bindings, your own app commands
and the self-test. It edits the same two files as `parachute config`, and it follows your
Omarchy theme. Hold the pointer over a setting to see its config key, so you can find the
same thing in the [configuration reference](configuration.md). `parachute settings --page
voice` opens a page directly.

## 11. Troubleshooting

Start with `parachute doctor`. It names the problem and prints the fix.

| What you see | What to do |
|---|---|
| `parachute: command not found` | `~/.local/bin` is not on your `PATH`. Add `export PATH="$HOME/.local/bin:$PATH"` to your shell profile. |
| `✗ Keyboard` in doctor | Your user cannot write `/dev/uinput`. Run the installer again and say yes to the uinput question, or run the commands doctor prints. Log out and in again afterwards. |
| `✗ Model  No model is set up.` | Do [step 4](#4-set-up-the-model-the-voice-and-the-checker). |
| `✗ Model server` | The server did not answer or refused the key. Check `model.base_url`, `model.provider` and the key (`parachute config show`). |
| "X is not in its list of N" next to a `✓` | Only a note. Gateways often list a part of their models. If runs fail, check the model id. |
| The agent cannot see a web page | Start Chromium or Chrome with `--force-renderer-accessibility` (see [step 5](#5-first-run)). |
| The agent cannot see Omarchy's Files or Calculator | Omarchy 4's own Files and Calculator (Folio, Omacalc) put nothing on the accessibility bus. GNOME apps, Chromium with the flag, LibreOffice and most GTK and Qt apps work. |
| The key does nothing | `parachute setup status`. Then `parachute setup conflicts`: another binding may own the key. |
| The bar item is missing after an update | Run `omarchy-restart-shell` once. |
| It hears nothing | `parachute listen --list-mics`, then set `voice.mic`. `parachute listen --once --quiet --save-audio heard.wav` writes what it heard. |
| It cuts you off, or waits too long | `parachute config set turn.preset patient` (or `fast`). |
| A request spoken over a loud answer is lost | There is no echo canceller. Wait for the answer, lower the volume, use headphones, or `parachute config set turn.barge_in false`. |
| `could not transcribe: ... request failed` | The speech server did not answer. Check it is running and that `voice.stt_model` is a model it serves. |
| It refused a step | With no terminal and no pill to ask on, risky steps are refused. Use the assistant (the pill asks), or `--yes`. |
| A setting seems ignored | An environment variable wins over the files. `parachute config show` names the source of every value. |

To watch what the agent types in its own shell: `parachute terminal`. To see what the
model sees: `parachute tree` and `parachute run -v "..."`.

Still stuck? Open an issue at
<https://github.com/mutex-solutions/parachute/issues> with the output of
`parachute doctor` (it prints no keys).

## 12. Uninstall

```sh
parachute setup bar --remove        # if you added the bar item
parachute setup bindings --remove   # if you added the keys with `parachute setup`
curl -fsSL https://raw.githubusercontent.com/mutex-solutions/parachute/main/install.sh | sh -s -- --uninstall
```

The installer removes the programs and what it added to Hyprland. Your settings and keys
in `~/.config/parachute` stay; add `--purge` to remove them too. Packages it installed
(`tmux`, `at-spi2-core`, `alsa-lib`) are left in place.

```console
== Removing Parachute
  ok: removed /home/me/.local/bin/parachute
  ok: removed /home/me/.local/bin/parachute-settings
  ok: removed /home/me/.local/bin/parachute-listen
  note: kept /home/me/.config/parachute (your settings and keys); --uninstall --purge removes it
```

## Next

- [Configuration reference](configuration.md): every key.
- [Talk to Parachute on Omarchy](omarchy.md): every `parachute listen` option, sessions,
  bindings by hand.
- [The overlay](overlay.md): the pill, the glow and the marks in detail.
- [How it works](how-it-works.md): from a spoken task to the done-check.
- [FAQ](faq.md).
