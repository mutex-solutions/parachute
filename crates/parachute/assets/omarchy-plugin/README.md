# Parachute in the Omarchy bar

A bar widget for the Omarchy 4.x shell (Quickshell), plugin id
`mutex-solutions.parachute`. It shows what Parachute is doing and opens its
Settings and menu.

| State | The mark |
|---|---|
| `idle` | canopy, cords and payload in the bar's text colour |
| `listening` | canopy in the accent colour, the payload pulses |
| `thinking` | the payload circles under the canopy, the smoke colours flow through the mark |
| `working` | canopy and cords breathe, the smoke colours flow |
| `asking` | canopy and payload in the theme's yellow, blinking every 1.2 s: Parachute waits for your answer |
| `done` | green, a tick under the canopy (2.6 s, then idle) |
| `error` | red, an exclamation mark under the canopy |

Left click: `parachute settings`. Right click: `parachute menu`. Middle click:
`parachute menu talk`. The tooltip is the watcher's.

With animations off in Omarchy (`omarchy toggle animations`) nothing moves; the
colours still say the state.

## Files

- `manifest.json`: the plugin manifest (`kinds: ["bar-widget"]`).
- `BarWidget.qml`: the widget. `@PARACHUTE_BIN@` in it is replaced with the
  path of the `parachute` binary when it is installed.

## Install

`parachute setup bar` does this (and `parachute setup bar --remove` undoes it):

```sh
mkdir -p ~/.config/omarchy/plugins/mutex-solutions.parachute
cp manifest.json BarWidget.qml ~/.config/omarchy/plugins/mutex-solutions.parachute/
omarchy-shell shell rescanPlugins
omarchy plugin enable mutex-solutions.parachute centerBegin   # or: right --index 0
```

`omarchy plugin enable` writes the entry into `bar.layout` of
`~/.config/omarchy/shell.json`; the shell follows that file live, so the icon
appears at once. Move it by dragging it along the bar, or with `omarchy bar move`.

Updating is different: the shell reads a plugin's QML once and keeps it until it
restarts. After replacing `BarWidget.qml`, run `omarchy-restart-shell`.

Remove:

```sh
omarchy plugin disable mutex-solutions.parachute
rm -r ~/.config/omarchy/plugins/mutex-solutions.parachute
omarchy-shell shell rescanPlugins
```

## Where the state comes from

The widget runs `parachute bar --watch --format json` for as long as it lives
and reads one JSON object per line:

```json
{"alt": "working", "class": "working", "tooltip": "Parachute is working\nOpening Chromium\nEsc stops it", "smoke": ["#bd93f9", "#ff79c6", "#8be9fd"]}
```

- `class` (or `alt`): `idle`, `listening`, `thinking`, `working`, `asking`, `done` or
  `error`. Anything else is shown as idle.
- `color`: the state's colour (`#rrggbb`), used when present; without it the
  widget picks the theme's own.
- `tooltip`: shown on hover.
- `smoke`: the three colours of Parachute's gradient. Without it the widget
  takes the theme's accent, `color5` and `color6` from its `colors.toml`.

If the watcher exits it is started again after 1, 2, 4, 8, 16, then every 30 s.
If no binary is found the icon stays idle and the tooltip says so.

## Settings

In the widget's entry in `shell.json`:

| Key | Meaning |
|---|---|
| `command` | Path of the `parachute` binary, tried first. |
| `outline` | `true` draws the canopy as an outline filled at 28 % instead of solid. |
| `demo` | Pin a state (`"working"`, ...) and start no watcher. For screenshots. |
