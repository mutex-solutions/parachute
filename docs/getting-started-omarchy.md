# Getting started on Omarchy

This page takes you from nothing to a working voice assistant on Omarchy (Hyprland). It
takes about ten minutes. The commands here were run on Omarchy 4; this page is for Parachute 0.3.0.

Other Linux desktops: the same steps work on plain Hyprland and on GNOME. The bar item and
the key bindings are for Hyprland only.

You need:

- Omarchy, or another Linux desktop with glibc 2.39 or newer (x86_64 or arm64);
- a model: an API key for Anthropic, OpenAI or any OpenAI-compatible server, or a local
  model (Ollama, llama.cpp, vLLM);
- for voice: a speech server on your network, or an ElevenLabs key. Voice is optional;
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

One line per check: `✓` works, `!` warning, `✗` broken, `-` not set up. Under a broken
line it prints the fix. On a fresh install only the model is missing:

```console
parachute doctor (0.3.0)
✓ desktop        Hyprland on Omarchy
✓ accessibility  AT-SPI bus reachable, 1 window visible (soffice)
✓ keyboard       keys are sent with uinput
✓ tmux           installed (the agent's own terminal)
- browser        no Chromium or Chrome running; for web tasks start it with --force-renderer-accessibility
✓ microphone     10 input devices (list them: parachute listen --list-mics)
✗ model          not set up: no model key: ...
- typesafe       not set up (optional: TYPESAFE_API_KEY adds Jev as the first done-checker)
- voice          not set up (optional: SPEECH_BASE_URL or ELEVENLABS_API_KEY for parachute listen)
```

It exits non-zero while something is broken. `parachute doctor --json` prints the same for
scripts.

## 3. Self-test (no model needed)

```sh
parachute demo
```

`parachute demo` (also `parachute selftest`) proves that Parachute can read and act on
this desktop. It uses no model and costs nothing. It only touches windows it opens itself.

```console
1/4 terminal: run a command in the agent's own terminal and read its output
    ✓ terminal       ran `echo parachute-selftest-$((73805+4400))` in tmux session `parachute` and read back parachute-selftest-78205 (143 ms)
2/4 app: open an app (Files or Document Viewer), wait for its window, read it, close it
    ✓ app            opened Document Viewer (org.gnome.Papers), read its window "Document Viewer": 8 nodes, 2 buttons; closed it (1390 ms)
3/4 keyboard: open a terminal window, type into it with the virtual keyboard, close it
    ✓ keyboard       typed an echo into its own terminal with uinput and read back parachute-typed-20368; closed the window (1196 ms)
4/4 voice: say one sentence with the speech backend
    - voice          no speech backend (set SPEECH_BASE_URL or ELEVENLABS_API_KEY)
demo passed: 3 of 4 steps ran (3 ok)
```

Leave a step out with `--skip terminal|app|keyboard|voice`. To see the pill in every
state, again with no model and no microphone:

```sh
parachute overlay --demo
```

## 4. Set the model and its key

Settings live in two files. You never need to open them; `parachute config set` writes
them and checks each value.

- `~/.config/parachute/config.toml`: everything that is not a secret.
- `~/.config/parachute/secrets.toml`: API keys, readable only by you (mode 0600).

Pick one:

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
# A local model with Ollama (no real key needed; any text works)
parachute config set model.provider openai
parachute config set model.base_url http://localhost:11434/v1
parachute config set model.name qwen4:35b
parachute config set secrets.api_key ollama
```

Do not put a real key on the command line: it would stay in your shell history. A script can
pipe it in: `parachute config set secrets.api_key < key-file`.

Then check:

```sh
parachute config check     # the files are valid
parachute config show      # every value in use, and where it comes from
parachute doctor           # now also asks the endpoint whether it accepts the key
```

```console
✓ model          gpt-6.1-terra, anthropic API at 127.0.0.1:18317
✓ model endpoint 127.0.0.1:18317 answers and accepts the key ... (28 ms)
```

The doctor check asks the endpoint for its list of models. It spends no tokens.

Notes:

- The installer also creates `~/.config/parachute/env`. That is the older format
  (`NAME=value` lines). It still works, but the two TOML files are the place to use now.
  `parachute config migrate` moves an old `env` file over.
- Environment variables (`PARACHUTE_MODEL`, `PARACHUTE_API_KEY`, ...) override the files.
- Every key is in the [configuration reference](configuration.md).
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
- Right click: a menu (Talk to Parachute, Stop, Settings…, Self-test, Help, Quit).
- Middle click: talk.

For another bar, run `parachute bar --watch` as a JSON module (`--format plain` prints
only the state word).

## 8. Voice

Parachute needs something that turns speech into text and text into speech. Pick one.

A speech server on your computer or network (any OpenAI-compatible one, for example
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

```console
$ parachute doctor
✓ speech server  127.0.0.1:8000 answers (HTTP 200) (90 ms)
$ parachute demo --skip terminal --skip app --skip keyboard
1/1 voice: say one sentence with the speech backend
    ✓ voice          said "Parachute is ready." with local (1.2 s of audio) (1544 ms)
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

Every setting, a connection test for the model, the key bindings, launch overrides and
the self-test. It edits the same two files as `parachute config`, and it follows your
Omarchy theme. Under each setting it shows the config key, so you can find the same thing
in the [configuration reference](configuration.md).

## 11. Troubleshooting

Start with `parachute doctor`. It names the problem and prints the fix.

| What you see | What to do |
|---|---|
| `parachute: command not found` | `~/.local/bin` is not on your `PATH`. Add `export PATH="$HOME/.local/bin:$PATH"` to your shell profile. |
| `✗ keyboard` in doctor | Your user cannot write `/dev/uinput`. Run the installer again and say yes to the uinput question, or run the commands doctor prints. Log out and in again afterwards. |
| `✗ model ... not set up` | Do [step 4](#4-set-the-model-and-its-key). |
| `✗ model endpoint` | The server did not answer or refused the key. Check `model.base_url`, `model.provider` and the key (`parachute config show`). |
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
