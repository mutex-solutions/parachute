// SPDX-License-Identifier: Apache-2.0
// Parachute in the Omarchy bar (Omarchy 4.x shell, Quickshell).
//
// One icon that shows what Parachute is doing. The state comes from
// `parachute bar --watch --format json`, which prints one JSON line per change:
//   {"alt": "<state>", "class": "<state>", "tooltip": "...", "smoke": ["#..", "#..", "#.."]}
// with <state> one of idle | listening | thinking | working | done | error.
//
// Left click: Settings. Right click: the Parachute menu. Middle click: talk.
import QtQuick
import QtQuick.Shapes
import Quickshell
import Quickshell.Io
import qs.Commons
import qs.Ui

BarWidget {
  id: root
  moduleName: "mutex-solutions.parachute"

  // ---- state ---------------------------------------------------------------
  property string phase: "idle"
  property string tip: ""
  // False once the watcher has exited with "command not found".
  property bool installed: true
  property int failures: 0

  readonly property bool listening: phase === "listening"
  readonly property bool busy: phase === "thinking" || phase === "working"
  readonly property bool done: phase === "done"
  readonly property bool failed: phase === "error"
  readonly property bool still: Style.reduceMotion

  readonly property var phases: ["idle", "listening", "thinking", "working", "done", "error"]

  function apply(line) {
    var text = String(line || "").trim()
    if (text === "") return
    var msg
    try { msg = JSON.parse(text) } catch (e) { return }
    if (!msg || typeof msg !== "object") return
    var next = String(msg["class"] || msg.alt || "idle")
    phase = phases.indexOf(next) >= 0 ? next : "idle"
    tip = String(msg.tooltip || "")
    if (Array.isArray(msg.smoke) && msg.smoke.length === 3) smoke3 = msg.smoke
    installed = true
    failures = 0
  }

  readonly property string tooltip: {
    if (!installed) return "Parachute is not installed (no `parachute` on PATH, in ~/.local/bin or ~/.cargo/bin)"
    if (tip !== "") return tip
    if (listening) return "Parachute is listening"
    if (busy) return "Parachute is working (Esc stops it)"
    if (done) return "Parachute is done"
    if (failed) return "Parachute hit a problem"
    return "Parachute"
  }

  // ---- colours ---------------------------------------------------------------
  // The bar's own colours come from the shell (they follow the theme live). The
  // smoke colours (magenta, cyan) and the green of "done" are the theme's ANSI
  // colours, read from its colors.toml; without them they are derived from the
  // accent.
  property var palette: ({})
  // The three colours of Parachute's smoky gradient, as the watcher resolved
  // them from the theme; the same ones the pill and the screen glow use.
  property var smoke3: []
  function smokeAt(i, fallback) {
    var v = smoke3[i]
    return typeof v === "string" && /^#[0-9a-fA-F]{6}$/.test(v) ? v : fallback
  }
  readonly property color ink: bar ? bar.barForeground : Color.bar.text
  readonly property color accent: themed("accent", themed("color4", Color.accent))
  readonly property color magenta: themed("color5", shifted(accent, 0.12))
  readonly property color cyan: themed("color6", shifted(accent, -0.18))
  readonly property color green: themed("color2", "#5fe3a1")
  readonly property color red: themed("color1", Color.urgent)

  function themed(key, fallback) {
    var v = palette[key]
    return typeof v === "string" && /^#[0-9a-fA-F]{6}$/.test(v) ? v : fallback
  }

  function shifted(c, by) {
    var h = c.hslHue < 0 ? 0.66 : c.hslHue
    return Qt.hsla((h + by + 1) % 1, Math.max(0.55, c.hslSaturation), Math.min(0.72, Math.max(0.55, c.hslLightness)), 1)
  }

  FileView {
    id: colorsFile
    path: Color.currentThemePath + "/colors.toml"
    watchChanges: true
    printErrors: false
    onFileChanged: reload()
    onLoaded: {
      var out = {}
      var lines = String(text()).split("\n")
      for (var i = 0; i < lines.length; i++) {
        var m = lines[i].match(/^\s*([A-Za-z0-9_]+)\s*=\s*["']?(#[0-9a-fA-F]{6})/)
        if (m) out[m[1]] = m[2]
      }
      root.palette = out
    }
  }

  // The theme directory is replaced on a switch; the accent changing says so.
  Connections {
    target: Color
    function onAccentChanged() { colorsFile.reload() }
  }

  // ---- the watcher -----------------------------------------------------------
  // Where the binary is, first match wins: `command` in this widget's
  // shell.json entry, the path `parachute setup bar` wrote here when it
  // installed the plugin, PATH, ~/.local/bin, ~/.cargo/bin.
  readonly property string installedBin: "@PARACHUTE_BIN@"
  readonly property string find:
    'for p in ' + Util.shellQuote(String(setting("command", ""))) + ' '
    + Util.shellQuote(installedBin.charAt(0) === "/" ? installedBin : "")
    + ' "$(command -v parachute 2>/dev/null)" "$HOME/.local/bin/parachute" "$HOME/.cargo/bin/parachute"; do '
    + '[ -n "$p" ] && [ -x "$p" ] && exec "$p" "$@"; done; exit 127'

  function parachute(args) {
    if (root.bar) root.bar.run("sh -c " + Util.shellQuote(find) + " parachute " + args)
  }

  Process {
    id: watcher
    command: ["sh", "-c", root.find, "parachute", "bar", "--watch", "--format", "json"]
    running: true
    stdout: SplitParser { onRead: function(line) { root.apply(line) } }
    onExited: function(exitCode) {
      root.installed = exitCode !== 127
      root.phase = "idle"
      root.tip = root.installed ? "Parachute's status watcher stopped; retrying" : ""
      root.failures = Math.min(root.failures + 1, 5)
      // 1, 2, 4, 8, 16, 30 s; a missing binary is looked for every 30 s.
      retry.interval = root.installed ? Math.min(30000, 1000 * Math.pow(2, root.failures - 1)) : 30000
      retry.restart()
    }
  }

  Timer {
    id: retry
    onTriggered: watcher.running = true
  }

  // A new `command` setting is tried at once, not at the next retry.
  onFindChanged: {
    if (watcher.running) watcher.running = false
    else { retry.interval = 50; retry.restart() }
  }

  // "done" shows its tick for a moment, then the icon is calm again even if
  // the watcher never says idle.
  Timer {
    interval: 2600
    running: root.done
    onTriggered: if (root.done) root.phase = "idle"
  }

  // ---- the icon --------------------------------------------------------------
  implicitWidth: button.implicitWidth
  implicitHeight: button.implicitHeight

  // Flows 0 -> 1 while Parachute thinks or works; moves the gradient.
  property real flow: 0
  NumberAnimation on flow {
    from: 0; to: 1
    duration: root.phase === "thinking" ? 2600 : 1700
    loops: Animation.Infinite
    running: root.busy && !root.still && root.visible
  }

  // Breathes 1 -> 0.45 -> 1 while it listens.
  property real breath: 1
  SequentialAnimation on breath {
    loops: Animation.Infinite
    running: root.listening && !root.still && root.visible
    NumberAnimation { from: 1; to: 0.45; duration: 900; easing.type: Easing.InOutSine }
    NumberAnimation { from: 0.45; to: 1; duration: 900; easing.type: Easing.InOutSine }
    onRunningChanged: if (!running) root.breath = 1
  }

  readonly property color solid: failed ? red : (done ? green : (listening || busy ? accent : ink))

  // A parachute: a scalloped canopy, four lines and the load. One filled path,
  // so the gradient runs through canopy and lines alike. Drawn on a 24 x 24
  // grid; the bar scales it to its icon size.
  Component {
    id: mark

    Shape {
      id: shape
      width: 24
      height: 24
      preferredRendererType: Shape.CurveRenderer
      opacity: root.listening && !root.still ? root.breath : 1

      Behavior on opacity {
        enabled: !root.listening
        NumberAnimation { duration: Style.duration(160) }
      }

      LinearGradient {
        id: smoke
        // Twice the icon's width, reflected, sliding left: the colours pass
        // through the icon without a seam.
        x1: 2 - 40 * root.flow; y1: 2
        x2: x1 + 20; y2: 22
        spread: ShapeGradient.ReflectSpread
        GradientStop { position: 0.0; color: root.smokeAt(0, root.accent) }
        GradientStop { position: 0.5; color: root.smokeAt(1, root.magenta) }
        GradientStop { position: 1.0; color: root.smokeAt(2, root.cyan) }
      }

      ShapePath {
        strokeWidth: -1
        strokeColor: "transparent"
        fillColor: root.solid
        fillGradient: root.busy && !root.still ? smoke : null
        fillRule: ShapePath.WindingFill

        Behavior on fillColor {
          enabled: !root.bar || root.bar.foregroundAnimationEnabled
          ColorAnimation { duration: Style.duration(180) }
        }

        // Canopy: a dome over three scallops.
        PathSvg { path: "M 1.5 11.5 C 1.5 5.6 6.2 1.5 12 1.5 C 17.8 1.5 22.5 5.6 22.5 11.5 C 21.2 9.9 19.9 9.4 19 9.4 C 17.6 9.4 16.3 10.1 15.5 11.5 C 14.7 10.1 13.4 9.4 12 9.4 C 10.6 9.4 9.3 10.1 8.5 11.5 C 7.7 10.1 6.4 9.4 5 9.4 C 4.1 9.4 2.8 9.9 1.5 11.5 Z" }
        // Lines, from the canopy's edge and its two inner points to the load.
        PathSvg { path: "M 1.5 11.5 L 3.3 11.1 L 12.4 20 L 11.2 20.6 Z" }
        PathSvg { path: "M 22.5 11.5 L 20.7 11.1 L 11.6 20 L 12.8 20.6 Z" }
        PathSvg { path: "M 7.7 11.2 L 9.3 11.2 L 12.5 20 L 11.3 20.2 Z" }
        PathSvg { path: "M 16.3 11.2 L 14.7 11.2 L 11.5 20 L 12.7 20.2 Z" }
        // The load.
        PathSvg { path: "M 12 18.9 A 1.9 1.9 0 1 1 11.99 18.9 Z" }
      }
    }
  }

  BarIconButton {
    id: button
    anchors.fill: parent
    bar: root.bar
    // "done" is a tick in the theme's green; every other state is the mark.
    text: root.done ? "\u{f012c}" : ""
    iconComponent: root.done ? null : mark
    foreground: root.done ? root.green : root.ink
    tooltipText: root.tooltip
    onPressed: function(b) {
      if (b === Qt.RightButton) root.parachute("menu")
      else if (b === Qt.MiddleButton) root.parachute("menu talk")
      else root.parachute("settings")
    }
  }
}
