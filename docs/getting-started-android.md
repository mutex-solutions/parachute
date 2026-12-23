# Getting started on Android

Parachute for Android runs the whole agent on the phone. It reads the screen through an
accessibility service, calls the model you choose with your own key, and taps and types
for you. No computer is needed after the install.

You need:

- a phone with Android 11 or newer (arm64; x86_64 emulators work too);
- an API key for a model: Anthropic, OpenAI, or your own OpenAI-compatible server (which may
  need no key).

## 1. Install the APK

1. On the phone, open the [releases page](https://github.com/mutex-solutions/parachute/releases)
   and download `parachute-<version>.apk` (about 11 MB).
2. Open the file. Android asks whether your browser may install apps; allow it, then tap
   Install.

Or from a computer with `adb`:

```sh
adb install -r parachute-0.3.0.apk
```

To check the download first, get `SHA256SUMS` from the same release and run
`sha256sum -c SHA256SUMS --ignore-missing` (it must print `parachute-0.3.0.apk: OK`).

Parachute is not on Google Play. If an older test build is on the phone and the install
fails with `INSTALL_FAILED_UPDATE_INCOMPATIBLE`, uninstall the old one first.

## 2. The welcome steps

Open Parachute. The first screen is "Set up Parachute": two permissions, the setup form,
and two optional shortcuts. One key is enough; everything else has a working default. Every
step can be left for later, and you can come back to this screen from Settings → Access and
shortcuts → "Go through the setup again".

![The welcome screen on first launch](images/android-setup.png)

**Needed**

| Step | Button | What happens |
|---|---|---|
| Microphone | Allow | Android asks for the microphone (and, on Android 13 and newer, for notifications). |
| Accessibility | Turn on | Android's accessibility settings open. Tap "Parachute" in the list, turn on "Use Parachute", and tap Allow when Android asks about full control. |
| Your AI key | Save and test | The form below. It folds away once the model has answered. |

**The form.** Paste your key, check the model, tap "Save and test".

| Card | What to fill in | Default |
|---|---|---|
| **Model** | "Provider": Anthropic, OpenAI or Other (OpenAI-compatible). "Address": filled in for Anthropic and OpenAI; for Other, for example `http://192.168.1.20:11434/v1`. "API key". "Model": once there is a key, Parachute reads the provider's model list and picks one; tap the arrow to choose another, or type a name. | Anthropic |
| **Voice in** | How Parachute hears you: "This phone's speech recognition", "ElevenLabs" (needs an ElevenLabs key) or "Your own speech server" (needs its address, for example `http://192.168.1.20:8000/v1`). | This phone's speech recognition |
| **Voice out** | How Parachute answers aloud: "This phone's voice", "ElevenLabs", "Your own speech server" or "Off". | This phone's voice |
| **Done-checker** | A TypeSafe Jev key. Jev then double-checks that a task is really done. Optional, recommended. | not set |

"Save and test" saves the form, then shows a result on each card: "Works · claude-sonnet-5-6
answered in 800 ms", or what is wrong and how to fix it. The model test asks one tiny
question, so it uses a few tokens. A Jev key is only saved, not tested.
If you switch the provider while a key is filled in, Parachute does not send that key to
the new provider until you paste another one or tap "Save and test".

**The accessibility switch is greyed out?** Android does that for apps installed from a
file. Open the phone's Settings → Apps → Parachute, tap ⋮ at the top right, then "Allow
restricted settings". Go back and turn the service on.

**Shortcuts · optional**

| Step | Button | What happens |
|---|---|---|
| Default assistant | Set | Android's assistant settings open. Choose Parachute as the digital assistant app. |
| Quick Settings tile | Add | Android asks whether to add the Parachute tile (Android 13 and newer). |

At the bottom:

- **Run self-test** checks the phone without any AI ([step 6](#6-self-test)).
- **Try the demo · no AI** plays a fixed story with the real pill: it opens Settings and
  goes Home. It needs the accessibility service.
- **Later** becomes **Start talking** when the three needed steps are done.

## 3. Talk to it

There are five ways to open Parachute:

- **Hold the power button**, or swipe up from a bottom corner. This works when Parachute
  is the phone's digital assistant.
- **The Quick Settings tile.** One tap to talk; a tap while it works stops it.
- **The Talk shortcut:** long-press the app icon.
- **The big button** in the app.
- **Type** in the app: "Or type what you need…".

![The home screen of the app](images/android-home.png)

A pill appears at the top of the screen and stays over every app until you close it.

![The pill, listening, over the home screen](images/android-tile.png)

- Say what you want: "Turn on dark theme", "Open Maps and find coffee nearby", "Set an
  alarm for 7".
- It says "On it." and works. The pill shows each step. The edge of the screen glows
  while Parachute is in charge, and each tap leaves a mark.
- When it is done it says the result and listens again. You do not tap for the next
  request.
- Start talking while it speaks and it stops to listen.

![The pill while it works in Settings](images/android-working.png)

**Stop.** Tap the red button on the pill, "Stop" in the notification, or the tile. It
stops within one step. The Back button does not stop it: Back belongs to the app
underneath. You cannot stop it by voice while it works, because the microphone is closed
then.

**Close.** Tap the pill's close button or swipe the pill up. The microphone is then off.
After 45 seconds without a word the microphone closes by itself; tap the pill to talk
again.

**More on the pill.** Tap the mark at its left to talk, or to say you are done talking.
Hold the mark to open Settings.

## 4. What it asks first

Parachute always asks before a step that sends a message or email, pays or buys, deletes,
posts in public, calls, or installs. This is decided by Parachute's own rules, not by the
model.

![The pill asks before it calls a number](images/android-approval.png)

- Only a tap on the pill can say yes. Your voice cannot, and the notification cannot.
- No answer within 20 seconds means no.
- On the lock screen a question cannot be answered, so it also means no.

**Plan check.** Parachute can also show its plan before it starts and wait for you.

![The plan on the pill, with Cancel and Start](images/android-plan.png)

- For every task: Settings → "Show me the plan first".
- For one task: begin with "plan first", for example "Plan first: turn on dark theme."

Tap Start or Cancel, or just say "yes" or "no". You can also say a change, and it makes a
new plan. No answer within 30 seconds means no.

## 5. Settings

![The Settings screen](images/android-settings.png)

| Page | What is there | Default |
|---|---|---|
| **Setup form** | The same four cards as on the welcome screen: Model, Voice in, Voice out and Done-checker, with "Save and test" ([step 2](#2-the-welcome-steps)). | the phone's own speech; no model and no key |
| **What it asks first** | The list of steps it always asks about. A model for the final "is it really done?" look (optional; empty lets Parachute pick a fast one). | empty |
| **Show me the plan first** | Show a short plan and wait for "start" before every task. | off |
| **Listening** | When you count as finished talking: Patient (1000 ms of silence), Normal (600 ms) or Fast (400 ms), or your own value from 300 to 2000 ms. "Smart end of turn" waits when a sentence is clearly unfinished. "Let me interrupt while it speaks". "Stay open until I close it". A live microphone meter. | Normal; all three on |
| **Appearance** | Theme: System, Light or Dark. Colours follow your wallpaper (Android 12 and newer). "Reduce motion". | System; full motion |
| **Access and shortcuts** | Whether Parachute is the digital assistant, whether the tile is added, the permissions, and "Go through the setup again". | |
| **Self-test**, **Help** | See below. | |

Each page saves when you leave it.

**Address.** Change it only for a gateway or your own server. There, `https://` works anywhere. Plain `http://` is accepted only for a host on your own
network: private and loopback addresses, Tailscale addresses, and names ending in
`.local`, `.lan`, `.internal`, `.home.arpa` or `.ts.net`.

## 6. Self-test

Home → Self-test → "Run the self-test". It takes about 15 seconds and uses no AI and no
key. It tests the phone, the permissions and Parachute's own engine.

![The self-test on an emulator: nobody spoke, and no assistant is set](images/android-selftest.png)

A line with a warning sign needs you, not a fix: here nobody spoke during "Hearing",
and Parachute is not yet the digital assistant.

| Check | What it does |
|---|---|
| Engine | Loads the shared Rust core and shows its version. |
| Accessibility | Parachute can read and tap. |
| Microphone | Records one second. |
| Speaking | The phone says a short line. |
| Hearing | Say a few words when this step runs. |
| Screen reading | Reads the current screen through the engine. |
| Screen control | Opens Settings, waits for it, goes Home. |
| Ways in | Tells you if another app is the digital assistant. |
| Model reachable | Always skipped: the self-test uses no AI. Use Settings → "Save and test". |

## 7. Permissions

| Permission | Why |
|---|---|
| Accessibility service | To read the screen as text and to tap, type and scroll. It also draws the pill, so no "display over other apps" permission is needed. |
| Microphone | To hear you. It is on only while the pill is open and listening. |
| Notifications | The running-task notification with Stop, and the result. |
| Internet | To call the model you set up (and ElevenLabs, your speech server or Jev, if you set them up). |
| Foreground service | Keeps the open assistant on top of other apps, and runs the task, until you close or stop it. |

Parachute does not ask for contacts, location, storage, the camera or SMS.

## 8. Privacy

- **No account, no Parachute server.** The phone talks straight to the model endpoint you
  set, with your key. There is no analytics or telemetry in the app.
- **What goes to the model:** your request, and the screen of the app it works in as text
  (labels, texts and positions from the accessibility tree). The text of password fields
  is blanked first. No screenshots are sent.
- **The checker:** the same endpoint by default. If you add a TypeSafe Jev key, the task
  and the screen text also go to TypeSafe.
- **Speech:** by default the phone's own speech recognition and text-to-speech are used (on
  the device when the phone offers that; some phones use their vendor's network service).
  With ElevenLabs or your own speech server as Voice in, your recorded request goes there;
  as Voice out, the reply text goes there.
- **What stays on the phone:** your settings; your keys, encrypted with a key in the
  Android Keystore; and a list of past runs (the request, the result and timings), which
  feeds "Recent". The app is excluded from Android backups. Uninstalling the app removes
  all of it.
- **What it will not do without you:** see [What it asks first](#4-what-it-asks-first).

## 9. Troubleshooting

Run the self-test first. It finds most problems.

| What you see | What to do |
|---|---|
| The accessibility switch is greyed out | Settings → Apps → Parachute → ⋮ → "Allow restricted settings". |
| "Turn on Parachute's accessibility service first." | Android turns the service off after an app update or a crash. Turn it on again in Settings → Accessibility. |
| No pill appears | The accessibility service draws the pill. Turn the service on. |
| Holding power opens another assistant | Settings → Apps → Default apps → Digital assistant app → Parachute. |
| "The key was refused." / "The provider does not know this model." | Settings: paste the whole key again or pick a model from the list, then "Save and test". |
| "http:// works only on your own network." | Use `https://`, or a host on your own network. |
| "Voice input isn't available on this device." | The phone has no speech recognition. In Settings → Voice in, choose ElevenLabs or your own speech server, or type your tasks. |
| It cuts you off, or waits too long | Settings → Listening: Patient or Fast. |
| The keys are gone after a restore or reset | The Keystore key was reset. Enter the keys again. |
| `INSTALL_FAILED_UPDATE_INCOMPATIBLE` | A build signed with another key is installed. Uninstall it, then install again. |

## 10. Uninstall

Long-press the app icon → App info → Uninstall, or `adb uninstall dev.parachute.android`.
If Parachute was the digital assistant, Android goes back to having none; choose another
under Default apps.

## For developers

Build the APK yourself (needs JDK 17 or newer, the Android SDK and NDK, and `cargo-ndk`):

```sh
./android/build.sh                # debug build
adb install -r android/app/build/outputs/apk/debug/app-debug.apk
./android/build.sh release        # release build; signing is in releasing.md
```

To reach a model gateway on your computer's network from a phone on USB, forward a port
and use `http://127.0.0.1:8317` as the address:

```sh
socat TCP-LISTEN:8317,bind=127.0.0.1,fork,reuseaddr TCP:GATEWAY_HOST:8317 &
adb reverse tcp:8317 tcp:8317
```

Debug builds also take test commands over adb (set settings, run a typed task, feed a WAV
file as the microphone); see
`android/app/src/debug/java/dev/parachute/android/DebugReceiver.kt`. Release builds do
not have them. Each run logs where the time went to logcat under `Parachute`. Debug builds
also log the task and every step there; release builds never log what you asked, what was
heard or what is on the screen, only events, codes and times.

You can also drive a phone from a computer with the `parachute` command:
`parachute --platform android tree`, `parachute --platform android run "..."`.

## Next

- [How it works](how-it-works.md)
- [FAQ](faq.md)
