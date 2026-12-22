# The pill, the glow and the marks (Omarchy / Hyprland)

`parachute-overlay` is what you see while Parachute listens and works: a small
pill at the top centre of the screen, a soft glow around the screen edge while
the agent is in charge, and a mark at every place it clicks or types.

It is plain Rust on Wayland layer-shell (smithay-client-toolkit), drawn on the
CPU (tiny-skia, cosmic-text). It needs no GPU, no toolkit and no config file.

## Try it

```sh
parachute overlay --demo        # every state in 41 s; no model, no microphone
parachute overlay --shots DIR   # a PNG of every state, in your current theme
parachute run --ui "Open LibreOffice Writer and type: hello"   # a task with the pill
parachute assistant toggle      # open the assistant; run it again to close it
parachute stop                  # stop the work in progress (what Esc does)
```

`PARACHUTE_UI=1` shows the pill for every `parachute run`; `PARACHUTE_UI=0`
never shows it.

## What the pill shows

| State | What you see |
|---|---|
| opening | the mark alone; "Starting…" when the microphone takes longer than a moment |
| listening | "Listening…"; the smoke follows your voice |
| heard | your words, in the same row, long enough to read (up to 2.6 s). When the task already runs, Esc stops it here too |
| plan check | the plan in a card, **Cancel** / **Start** across the row. With the voice session a spoken yes or no answers it too (`parachute run --plan`, `parachute listen --plan`) |
| thinking, working | what it is doing now (bold, "Opening Files"), the task, the step number, an `Esc` key cap and a solid red **Stop**. The pill keeps one width for the whole task, from the words you said to the last step ("Stopping…" included), and Stop is drawn on its own layer, so it never moves or fades. That width is sized for the request: 500 for a short one, growing to 680 for a long one, so a normal request is shown whole beside every headline. Nothing is cut with "…": a row that still does not fit scrolls slowly inside its place, there and back (with reduced motion it stands still and fades at the end). The smoke stays at the two ends and along the edges, not under the words. The step number ("Step 2") gives its place to the seconds of a wait of 2 s or more, so the row keeps its room for the request; both leave when the request would not fit beside them, except a wait of 10 s or more. Beside the name of an action a request that does not fit is left out, never cut; it is back while the pill plans or checks. After the first action the pill says "Planning…", not "Thinking…", because the edge glows |
| approval | a countdown ring, a headline that names the thing ("Empty Trash?"), the literal action in a box, two equal buttons that say the action (`Don't delete` / `Delete`). No answer means no. The buttons are dim for the first half second, so a click meant for the app below does not answer. A question too long for the card cannot be allowed. After a no the pill says who said it ("You said no, so I stopped there."). The countdown pauses while the pointer is over the card |
| done | a check mark and the result; it stays 4 s plus 40 ms a character. A long result opens as a card of up to six lines; it stays while the pointer rests on it |
| error | a short sentence in plain words, or a card; it stays as long as a result |
| idle | says "Still listening" once, then only the mark, with a green dot while the microphone is open |

While the agent is in charge the screen edge glows on every monitor; during an
approval the glow turns amber, pulls back and stops moving. Red is only ever
Stop or an error; green is done; amber is waiting. The smoke never uses them. Every click, key and typed text
leaves a short mark where it happened.

## Keys

Bind one key to the assistant. On Omarchy (`~/.config/hypr/bindings.lua`):

```lua
o.bind("SUPER + ALT + SPACE", "Parachute", "parachute assistant toggle")
```

On a hyprlang config:

```
bind = SUPER ALT, SPACE, exec, parachute assistant toggle
```

`parachute setup bindings` (the Omarchy shell integration) writes this for you.

**Escape** stops the work. The overlay binds Escape in Hyprland only while there
is work to stop (and for 2.5 s after it ends), then gives it back, so your apps
get Escape as usual the rest of the time. Your own Escape bindings are never
touched: Parachute adds its binding beside them and later removes only that one,
by its handle. (On a Hyprland without the Lua config a key can only be unbound as
a whole, so there Escape is taken only when nothing else is bound to it; Stop on
the pill always works.) A second Escape within 2.5 s of a stop closes the pill.
Nothing is written to your config. If
the overlay is ever gone while the binding is still there, the next Escape
removes it.

## It does not get in the way

- Clicks go through everything except the pill itself (the input region is the
  pill's rectangle; the glow and the marks have an empty input region).
- It never takes the keyboard (`keyboard_interactivity = none`).
- The agent does not see it: layer surfaces are not windows, so
  `parachute tree` and `parachute windows` never list it.
- Cost on a Ryzen 9 7945HX, one core: about 7 % while listening, 6–9 % while
  working with the glow on, 7–8 % with a question up, 0 % once an idle pill has
  settled. The three seconds in which a card opens peak at 11–14 %. Morphs are
  drawn 60 times a second, settled smoke 12 to 30 times.
  `cargo run --release -p parachute-overlay --example bench` times a frame.

## Look

Colours come from the current Omarchy theme
(`~/.local/state/omarchy/current/theme/colors.toml`) and change with it while
the pill is open. Without Omarchy it uses a built-in dark or light palette. The
font is the desktop's monospace font.

The body is blurred glass. The overlay asks Hyprland for this itself when it
starts; to make it part of your config instead:

```lua
hl.layer_rule({ match = { namespace = "^parachute-pill$" }, blur = true, ignore_alpha = 0.3 })
hl.layer_rule({ match = { namespace = "^(parachute-pill|parachute-aura|parachute-marks)$" }, no_anim = true })
```

`PARACHUTE_REDUCE_MOTION=1`, or Hyprland animations switched off, gives a still
pill: no drifting smoke, no morphs, states cross-fade.

Morphs between states run at 60 frames a second. The settled smoke is drawn on the
processor and runs slower (30 a second while listening, 20 while working), which keeps
the overlay under a tenth of one core. `PARACHUTE_SMOOTH=1` draws the settled smoke at
60 a second too, for about twice the processor time.

## How the parts talk

The overlay listens on `$XDG_RUNTIME_DIR/parachute/ui.sock`
(`PARACHUTE_UI_SOCK` overrides). The agent sends one JSON object per line; the
overlay answers the same way. The types are in
`crates/parachute-core/src/ui_event.rs`.

```jsonc
// agent -> overlay
{"type":"open"} {"type":"listening"} {"type":"level","level":0.42}
{"type":"heard","text":"Empty the trash"}
{"type":"plan_check","id":1,"tldr":"I will …","timeout_ms":60000}
{"type":"working","task":"Empty the trash"}
{"type":"step","index":2,"title":"Go to Trash"}
{"type":"doing","text":"Waiting for Trash"}   // what happens this moment; the pill counts a wait over 1 s
{"type":"action","label":"click Empty","kind":"click","rect":[812,560,96,36]}
{"type":"approval","id":2,"what":"click \"Empty Trash\"","timeout_ms":20000}
{"type":"checking"} {"type":"done","ok":true,"summary":"Trash is empty.","text":"Trash is empty."}
{"type":"error","message":"I could not reach the model."}
{"type":"idle"} {"type":"dismiss"} {"type":"stop_request"} {"type":"ping"}
// overlay -> agent
{"type":"approval_reply","id":2,"allow":true} {"type":"plan_reply","id":1,"ok":true}
{"type":"stop"} {"type":"dismissed"} {"type":"status","phase":"working"}
```

`rect` is in global logical pixels (Hyprland's layout coordinates). Unknown
types are ignored on both sides, so old and new versions can talk.

If the agent's connection closes in the middle of a task, the pill says so
("The task ended without a result.") instead of pretending to work.

## Testing it by hand

```sh
cargo test -p parachute-overlay                              # state machine, layout, theme, events
cargo run -p parachute-overlay --example shots -- out/       # PNGs without a compositor
cargo run --release -p parachute-overlay --example poke click   # a real click where the pointer is
PARACHUTE_OVERLAY_DEBUG=1 parachute overlay --open           # logs pointer events
```
