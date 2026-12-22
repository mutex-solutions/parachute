// SPDX-License-Identifier: Apache-2.0
// Parachute in the Omarchy bar (Omarchy 4.x shell, Quickshell).
//
// One icon that shows what Parachute is doing. The state comes from
// `parachute bar --watch --format json`, which prints one JSON line per change:
//   {"alt": "<state>", "class": "<state>", "tooltip": "...", "smoke": ["#..", ...]}
// with <state> one of idle | listening | thinking | working | asking | done |
// error. A state it does not know is shown as idle.
//
// Left click: Settings. Right click: the Parachute menu. Middle click: talk.
import QtQuick
import QtQuick.Shapes
import Quickshell
import Quickshell.Io
import qs.Commons
import qs.Commons as Commons
import qs.Ui

BarWidget {
  id: root
  moduleName: "mutex-solutions.parachute"

  // ---- state ---------------------------------------------------------------
  // `demo` in this widget's shell.json entry pins a state and starts no
  // watcher: for screenshots and for looking at the animations.
  readonly property string demo: String(setting("demo", ""))
  property string phase: demo !== "" ? demo : "idle"
  property string tip: ""
  // The state's colour as the watcher resolved it; empty: the theme's here.
  property string tint: ""
  // False once the watcher has exited with "command not found".
  property bool installed: true
  property int failures: 0

  readonly property bool listening: phase === "listening"
  readonly property bool busy: phase === "thinking" || phase === "working"
  // Waiting for the user: a plan to confirm, or an approval.
  readonly property bool asking: phase === "asking"
  readonly property bool done: phase === "done"
  readonly property bool failed: phase === "error"
  readonly property bool still: Style.reduceMotion
  // States that show a badge at the mark's lower right.
  readonly property bool badged: phase !== "idle"

  readonly property var phases: ["idle", "listening", "thinking", "working", "asking", "done", "error"]

  function apply(line) {
    var text = String(line || "").trim()
    if (text === "") return
    var msg
    try { msg = JSON.parse(text) } catch (e) { return }
    if (!msg || typeof msg !== "object") return
    var next = String(msg["class"] || msg.alt || "idle")
    phase = phases.indexOf(next) >= 0 ? next : "idle"
    tip = String(msg.tooltip || "")
    tint = typeof msg.color === "string" && /^#[0-9a-fA-F]{6}$/.test(msg.color) ? msg.color : ""
    if (Array.isArray(msg.smoke) && msg.smoke.length >= 3) smoke3 = msg.smoke.slice(0, 3)
    installed = true
    failures = 0
  }

  readonly property string tooltip: {
    if (!installed) return "Parachute is not installed\nThe parachute command was not found"
    if (tip !== "") return tip
    if (listening) return "Parachute is listening"
    if (busy) return "Parachute is working\nEsc stops it"
    if (asking) return "Parachute needs your answer"
    if (done) return "Parachute is done"
    if (failed) return "Parachute could not finish"
    return "Parachute"
  }

  // ---- colours ---------------------------------------------------------------
  // The bar's own colours come from the shell (they follow the theme live). The
  // smoke colours (magenta, cyan) and the green of "done" are the theme's ANSI
  // colours, read from its colors.toml; without them they are derived from the
  // accent.
  property var themeColors: ({})
  // The three colours of Parachute's smoky gradient, as the watcher resolved
  // them from the theme; the same ones the pill and the screen glow use.
  property var smoke3: []
  function smokeAt(i, fallback) {
    var v = smoke3[i]
    return typeof v === "string" && /^#[0-9a-fA-F]{6}$/.test(v) ? v : fallback
  }
  readonly property color ink: bar ? bar.barForeground : Commons.Color.bar.text
  readonly property color accent: themed("accent", themed("color4", Commons.Color.accent))
  readonly property color magenta: themed("color5", shifted(accent, 0.12))
  readonly property color cyan: themed("color6", shifted(accent, -0.18))
  readonly property color green: themed("color2", "#5fe3a1")
  readonly property color red: themed("color1", Commons.Color.urgent)
  readonly property color yellow: themed("color3", Commons.Color.warning)

  function themed(key, fallback) {
    var v = themeColors[key]
    return typeof v === "string" && /^#[0-9a-fA-F]{6}$/.test(v) ? v : fallback
  }

  function shifted(c, by) {
    var h = c.hslHue < 0 ? 0.66 : c.hslHue
    return Qt.hsla((h + by + 1) % 1, Math.max(0.55, c.hslSaturation), Math.min(0.72, Math.max(0.55, c.hslLightness)), 1)
  }

  FileView {
    id: colorsFile
    path: Commons.Color.currentThemePath + "/colors.toml"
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
      root.themeColors = out
    }
  }

  // The theme directory is replaced on a switch; the accent changing says so.
  Connections {
    target: Commons.Color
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
    running: root.demo === ""
    stdout: SplitParser { onRead: function(line) { root.apply(line) } }
    onExited: function(exitCode) {
      if (root.demo !== "") return
      root.installed = exitCode !== 127
      root.phase = "idle"
      root.tip = root.installed ? "Parachute stopped answering\nTrying again…" : ""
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
    if (root.demo !== "") return
    if (watcher.running) watcher.running = false
    else { retry.interval = 50; retry.restart() }
  }

  // "done" shows its tick for a moment, then the icon is calm again even if
  // the watcher never says idle.
  Timer {
    interval: 2600
    running: root.done && root.demo === ""
    onTriggered: if (root.done) {
      root.phase = "idle"
      root.tip = root.tip.replace("Parachute is done", "Parachute is ready")
    }
  }

  // ---- the icon --------------------------------------------------------------
  implicitWidth: button.implicitWidth
  implicitHeight: button.implicitHeight

  readonly property bool outlined: setting("outline", false) === true
  readonly property bool moving: !still && visible && !underFullscreen

  // The smoke colours flow through the mark while Parachute thinks or works.
  property color flowing: smokeAt(0, accent)
  SequentialAnimation on flowing {
    loops: Animation.Infinite
    running: root.busy && root.moving
    ColorAnimation { to: root.smokeAt(1, root.magenta); duration: 900; easing.type: Easing.InOutSine }
    ColorAnimation { to: root.smokeAt(2, root.cyan); duration: 900; easing.type: Easing.InOutSine }
    ColorAnimation { to: root.smokeAt(0, root.accent); duration: 900; easing.type: Easing.InOutSine }
  }

  // 0 -> 1 -> 0, slow: the badge's pulse while listening, the dome's breath
  // while working.
  property real breath: 0
  SequentialAnimation on breath {
    loops: Animation.Infinite
    running: (root.listening || root.phase === "working") && root.moving
    NumberAnimation { from: 0; to: 1; duration: 800; easing.type: Easing.InOutSine }
    NumberAnimation { from: 1; to: 0; duration: 800; easing.type: Easing.InOutSine }
    onRunningChanged: if (!running) root.breath = 0
  }

  // 0 -> 1 every 2.4 s: which of the three dots is lit while thinking.
  property real orbit: 0.25
  NumberAnimation on orbit {
    from: 0; to: 1; duration: 2400; loops: Animation.Infinite
    running: root.phase === "thinking" && root.moving
    onRunningChanged: if (!running) root.orbit = 0.25
  }

  // 1 -> 0.7 -> 1 every 1.2 s while Parachute waits for an answer.
  property real blink: 1
  SequentialAnimation on blink {
    loops: Animation.Infinite
    running: root.asking && root.moving
    NumberAnimation { from: 1; to: 0.7; duration: 600; easing.type: Easing.InOutSine }
    NumberAnimation { from: 0.7; to: 1; duration: 600; easing.type: Easing.InOutSine }
    onRunningChanged: if (!running) root.blink = 1
  }

  readonly property color own: failed ? red : (done ? green : (asking ? yellow : (listening || busy ? accent : ink)))
  readonly property color paint: phase === "idle" ? ink
    : (busy && !still ? flowing : (tint !== "" ? tint : (busy ? smokeAt(0, accent) : own)))

  // Parachute's mark, the canopy (design tokens, section 7), on its 24 x 24
  // grid: a scalloped dome, two cords and the payload. The whole mark is the
  // same in every state; the colour and a small badge at the lower right say
  // what Parachute is doing (dot: listening, three dots: thinking, ring:
  // asking, tick: done, "!": error, play triangle: working, while the dome breathes).
  // While a badge shows, the mark tucks up and to the left so the badge has a
  // corner of its own and never touches the cords. Listening also hollows the
  // canopy, so it cannot be mistaken for working (same colour, filled).
  // The bar scales the mark to its icon size from the frame below, which never
  // changes, so the moving parts do not make the icon jump.
  Component {
    id: mark

    Shape {
      id: frame
      width: 24
      height: 24
      preferredRendererType: Shape.CurveRenderer
      opacity: root.blink

      readonly property real stroke: 2
      // The badge's centre.
      readonly property real bx: 19.8
      readonly property real by: 19.8

      ShapePath {
        strokeWidth: -1
        strokeColor: "transparent"
        fillColor: "transparent"
        PathSvg { path: "M 1 1.6 H 23 V 23.6 H 1 Z" }
      }

      Shape {
        width: 24
        height: 24
        preferredRendererType: Shape.CurveRenderer
        transformOrigin: Item.TopLeft
        scale: tuck * (root.phase === "working" ? 0.97 + 0.06 * root.breath : 1)
        // Making room for a badge is a short move, not a jump.
        property real tuck: root.badged ? 0.82 : 1
        Behavior on tuck {
          enabled: root.moving
          NumberAnimation { duration: 160; easing.type: Easing.OutCubic }
        }

        // The canopy: a dome over three scallops. Filled, because an outline
        // this small turns to mush.
        ShapePath {
          strokeWidth: root.listening ? 1.8 : (root.outlined ? 2 : 1)
          strokeColor: root.paint
          fillColor: root.listening ? "transparent"
            : (root.outlined ? Qt.rgba(root.paint.r, root.paint.g, root.paint.b, 0.28) : root.paint)
          joinStyle: ShapePath.RoundJoin
          PathSvg { path: "M 2 12.5 A 10 10 0 0 1 22 12.5 Q 18.67 10.1 15.33 12.5 Q 12 10.1 8.67 12.5 Q 5.33 10.1 2 12.5 Z" }
        }

        // Cords.
        ShapePath {
          strokeWidth: frame.stroke * 0.85
          strokeColor: root.paint
          fillColor: "transparent"
          capStyle: ShapePath.RoundCap
          joinStyle: ShapePath.RoundJoin
          PathSvg { path: "M 2.2 12.6 L 12 21 M 21.8 12.6 L 12 21" }
        }

        // The payload, where the cords meet.
        ShapePath {
          strokeWidth: -1
          strokeColor: "transparent"
          fillColor: root.paint
          PathSvg { path: "M 10.1 21.2 a 1.9 1.9 0 1 0 3.8 0 a 1.9 1.9 0 1 0 -3.8 0 Z" }
        }
      }

      // The badge. Done: a tick. Error: an exclamation mark.
      Shape {
        width: 24
        height: 24
        preferredRendererType: Shape.CurveRenderer
        visible: root.done || root.failed
        ShapePath {
          strokeWidth: root.failed ? 3 : 2.4
          strokeColor: root.paint
          fillColor: "transparent"
          capStyle: ShapePath.RoundCap
          joinStyle: ShapePath.RoundJoin
          PathSvg { path: root.failed ? "M 19.8 14.6 L 19.8 19.2 M 19.8 22.6 L 19.8 22.61" : "M 15.4 19.4 L 18.2 22.4 L 22.8 16.2" }
        }
      }

      // Working: a small play triangle.
      Shape {
        width: 24
        height: 24
        preferredRendererType: Shape.CurveRenderer
        visible: root.phase === "working"
        ShapePath {
          strokeWidth: 1.4
          strokeColor: root.paint
          fillColor: root.paint
          joinStyle: ShapePath.RoundJoin
          PathSvg { path: "M 17.4 16.4 L 22.8 19.8 L 17.4 23.2 Z" }
        }
      }

      // Listening: a dot that pulses. Asking: a ring (a different shape, so it
      // reads without colour too).
      Rectangle {
        readonly property real r: root.asking ? 3.9 : 3.3 + 0.7 * root.breath
        visible: root.listening || root.asking
        x: frame.bx - r
        y: frame.by - r
        width: 2 * r
        height: 2 * r
        radius: r
        color: root.asking ? "transparent" : root.paint
        border.width: root.asking ? 2 : 0
        border.color: root.paint
      }

      // Thinking: three dots in a row, lit one after the other.
      Repeater {
        model: 3
        Rectangle {
          required property int index
          visible: root.phase === "thinking"
          x: 13.2 + 4.1 * index
          y: 20
          width: 2.8
          height: 2.8
          radius: 1.4
          color: root.paint
          opacity: root.moving ? 0.45 + 0.55 * Math.max(0, Math.cos((root.orbit - index / 3) * 2 * Math.PI)) : 1
        }
      }
    }
  }

  BarIconButton {
    id: button
    anchors.fill: parent
    bar: root.bar
    text: ""
    iconComponent: mark
    tooltipText: root.tooltip
    onPressed: function(b) {
      if (b === Qt.RightButton) root.parachute("menu")
      else if (b === Qt.MiddleButton) root.parachute("menu talk")
      else root.parachute("settings")
    }
  }
}
