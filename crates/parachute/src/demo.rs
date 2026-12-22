//! `parachute demo` (also `parachute selftest`): fixed programs, no model.
//!
//! It proves on this desktop that Parachute can act and read back what happened:
//!
//! 1. `terminal`: run a command in the agent's own terminal and read its output.
//! 2. `app`: open an app (Files or Document Viewer), wait for its window, read its
//!    tree, close it.
//! 3. `keyboard`: open a terminal window of its own, type a command into it with
//!    the virtual keyboard, read the result, close it.
//! 4. `voice`: say one sentence, when a speech backend is set up.
//!
//! Safety: it only types into, and only closes, windows it opened itself. Before
//! every key press it checks that its own window is the focused one.

use crate::doctor::which;
use crate::report::{self, Line};
use anyhow::{Context, Result, anyhow, bail};
use parachute_core::{Backend, Effect, Program, Session};
use parachute_linux::hypr_lua::Dispatch;
use parachute_linux::{LinuxBackend, hypr, launch, terminal};
use std::collections::BTreeSet;
use std::io::{IsTerminal, Write};
use std::process::Stdio;
use std::time::{Duration, Instant};

/// A step of the demo, for `--skip`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Step {
    Terminal,
    App,
    Keyboard,
    Voice,
}

impl Step {
    const ALL: [Step; 4] = [Step::Terminal, Step::App, Step::Keyboard, Step::Voice];

    fn id(self) -> &'static str {
        match self {
            Step::Terminal => "terminal",
            Step::App => "app",
            Step::Keyboard => "keyboard",
            Step::Voice => "voice",
        }
    }

    /// What it does, shown while it runs.
    fn what(self) -> &'static str {
        match self {
            Step::Terminal => "Running a command and reading its output…",
            Step::App => "Opening an app, reading its window and closing it…",
            Step::Keyboard => "Opening a terminal and typing into it. Do not type now…",
            Step::Voice => "Saying one sentence…",
        }
    }

    fn run(self) -> Outcome {
        match self {
            Step::Terminal => terminal_step(),
            Step::App => app_step(),
            Step::Keyboard => keyboard_step(),
            Step::Voice => voice_step(),
        }
    }
}

/// How a step ended: what it saw, or why it did not run, or what went wrong.
enum Outcome {
    /// In plain words, and the technical detail.
    Passed(String, String),
    Skipped(String),
    Failed {
        detail: String,
        fix: String,
    },
}

fn failed(e: anyhow::Error, fix: &str) -> Outcome {
    Outcome::Failed {
        detail: sentence(&format!("{e:#}")),
        fix: fix.to_string(),
    }
}

/// An error text as a sentence: a capital first letter and a full stop.
fn sentence(text: &str) -> String {
    let text = text.trim().trim_end_matches('.');
    let mut c = text.chars();
    c.next().map_or_else(String::new, |f| {
        f.to_uppercase().chain(c).collect::<String>() + "."
    })
}

/// Run the steps not in `skip`, print each as it goes, and return the exit code. With
/// `progress` the JSON output starts with one line per step as it starts and ends, which
/// the Settings window shows live.
pub fn run(json: bool, progress: bool, skip: &[Step]) -> i32 {
    let (color, width) = (report::use_color(), report::width());
    // The running step is shown on a line that its result then replaces.
    let live = !json && std::io::stdout().is_terminal();
    let steps: Vec<Step> = Step::ALL.into_iter().filter(|s| !skip.contains(s)).collect();
    if !json {
        let name = format!("Parachute {} · self-test", env!("CARGO_PKG_VERSION"));
        println!("\n  {}", report::bold(&name, color));
        println!("  No AI is used. It only touches windows it opens itself.\n");
    }
    let mut lines = Vec::new();
    for step in &steps {
        let running = Line::skip(step.id(), step.what());
        if json && progress {
            println!(
                "{}",
                serde_json::json!({"id": running.id, "label": running.label, "status": "running", "detail": running.detail})
            );
        } else if live {
            // One line only, so that it can be wiped.
            let text = format!("  · {:<15} {}", running.label, running.detail);
            print!("{}", text.chars().take(width - 1).collect::<String>());
        }
        let _ = std::io::stdout().flush();
        let t = Instant::now();
        let outcome = step.run();
        let ms = t.elapsed().as_millis() as u64;
        let line = match outcome {
            Outcome::Passed(detail, note) => Line::ok(step.id(), detail).note(note).ms(ms),
            Outcome::Skipped(why) => Line::skip(step.id(), why),
            Outcome::Failed { detail, fix } => Line::fail(step.id(), detail, fix).ms(ms),
        };
        if json && progress {
            if let Ok(text) = serde_json::to_string(&line) {
                println!("{text}");
            }
        } else if !json {
            let wipe = if live { "\r\x1b[2K" } else { "" };
            print!("{wipe}{}", line.render(color, width));
        }
        lines.push(line);
    }
    let ok = report::all_ok(&lines);
    if json {
        println!("{}", report::json("steps", &lines));
    } else {
        println!("\n  {}", report::bold(&report::summary(&lines), color));
        if ok {
            println!("  Parachute can read and act on this desktop.\n");
        } else {
            println!("  Run parachute doctor to find the cause.\n");
        }
    }
    if ok { 0 } else { 1 }
}

/// Two numbers whose sum the shell must compute, so the expected output is not
/// part of the command line that was typed.
fn sum_parts() -> (u32, u32) {
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(4242);
    (10_000 + n % 80_000, 1_000 + (n / 7) % 9_000)
}

/// The program of the terminal step: run `echo`, wait for the computed text.
pub fn terminal_program(a: u32, b: u32) -> (String, String) {
    let marker = format!("parachute-selftest-{}", a + b);
    let src = serde_json::json!({
        "version": 1,
        "steps": [
            {"shell": format!("echo parachute-selftest-$(({a}+{b}))")},
            {"wait_until": {"test": {"output": marker}, "timeout_ms": 8000}}
        ],
        "goal": {"output": marker}
    });
    (src.to_string(), marker)
}

/// The program of the app step: open the app, wait until its window is the one
/// in front (under any of the names the app uses on the accessibility bus) and
/// its tree has content.
pub fn app_program(desktop_id: &str, names: &[&str]) -> String {
    let named: Vec<serde_json::Value> = names.iter().map(|n| serde_json::json!({"window": n})).collect();
    let shown = serde_json::json!({"all": [{"any": named}, {"exists": {"role": "button"}}]});
    serde_json::json!({
        "version": 1,
        "steps": [
            {"open": desktop_id},
            {"wait_until": {"test": shown, "timeout_ms": 15000, "stable_ms": 300}}
        ],
        "goal": shown
    })
    .to_string()
}

/// Run a fixed program with the real runtime, as `parachute do` does.
fn run_program(src: &str) -> Result<(LinuxBackend, u32)> {
    let program = Program::parse(src).map_err(|e| anyhow!("built-in program is invalid: {e}"))?;
    let backend = LinuxBackend::new(None).context("cannot reach the accessibility bus")?;
    let mut session = Session::new(&program, backend);
    let run = session
        .run()
        .map(|stats| stats.steps)
        .map_err(|f| (f.path.clone(), f.reason, f.elapsed_ms));
    match run {
        Ok(steps) => Ok((session.into_backend(), steps)),
        Err((path, reason, elapsed_ms)) => {
            let failed_effects: Vec<String> = session
                .backend()
                .log
                .iter()
                .filter(|l| !l.ok)
                .map(|l| format!("{}: {}", l.effect, l.note))
                .collect();
            bail!(
                "the program stopped at {path} ({reason:?} after {elapsed_ms} ms){}",
                if failed_effects.is_empty() {
                    String::new()
                } else {
                    format!("; {}", failed_effects.join("; "))
                }
            )
        }
    }
}

fn terminal_step() -> Outcome {
    const FIX: &str = "Install tmux. On Omarchy:\nomarchy-pkg-add tmux";
    if !terminal::available() {
        return failed(anyhow!("The program tmux is missing"), FIX);
    }
    let (a, b) = sum_parts();
    let (src, marker) = terminal_program(a, b);
    match run_program(&src) {
        Ok(_) => Outcome::Passed(
            "Ran a command and read its output.".into(),
            format!(
                "echo parachute-selftest-$(({a}+{b})) in the tmux session {}, read back {marker}",
                terminal::SESSION
            ),
        ),
        Err(e) => failed(e, FIX),
    }
}

/// An app the app step can use: one that shows its content on the accessibility bus.
struct DemoApp {
    /// Desktop entry id.
    id: &'static str,
    /// What the user calls it.
    label: &'static str,
    /// Names the app may have on the accessibility bus.
    names: &'static [&'static str],
    /// Part of its Hyprland window class, lower case.
    class: &'static str,
}

/// Tried in this order. Omarchy 4's own Files and Calculator (Folio, Omacalc) put
/// nothing on the accessibility bus, so the GNOME apps it ships are used.
const APPS: [DemoApp; 4] = [
    DemoApp {
        id: "org.gnome.Nautilus",
        label: "Files",
        names: &["org.gnome.Nautilus", "nautilus"],
        class: "nautilus",
    },
    DemoApp {
        id: "org.gnome.Papers",
        label: "Document Viewer",
        names: &["papers", "org.gnome.Papers"],
        class: "papers",
    },
    DemoApp {
        id: "org.gnome.TextEditor",
        label: "Text Editor",
        names: &["gnome-text-editor", "org.gnome.TextEditor"],
        class: "texteditor",
    },
    DemoApp {
        id: "org.gnome.Calculator",
        label: "Calculator",
        names: &["gnome-calculator", "org.gnome.Calculator"],
        class: "calculator",
    },
];

fn addresses() -> BTreeSet<String> {
    hypr::clients().into_iter().map(|w| w.address).collect()
}

/// Wait for a window that was not there `before` and that `matches`.
fn new_window(
    before: &BTreeSet<String>,
    timeout: Duration,
    matches: impl Fn(&hypr::Window) -> bool,
) -> Option<hypr::Window> {
    let end = Instant::now() + timeout;
    loop {
        let found = hypr::clients()
            .into_iter()
            .find(|w| !before.contains(&w.address) && matches(w));
        if found.is_some() || Instant::now() >= end {
            return found;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Close a window this demo opened, and wait until it is gone.
fn close_window(w: &hypr::Window) -> Result<()> {
    hypr::dispatch(&Dispatch::Close(w.selector()))?;
    let end = Instant::now() + Duration::from_secs(5);
    while addresses().contains(&w.address) {
        if Instant::now() >= end {
            bail!("window {:?} ({}) did not close", w.title, w.class);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

fn app_step() -> Outcome {
    const FIX: &str = "Look at the line Screen reading in parachute doctor.";
    if !hypr::detected() {
        return read_active_window();
    }
    let Some(app) = APPS.iter().find(|a| launch::find(a.id).as_deref() == Some(a.id)) else {
        return Outcome::Skipped(
            "No app to test with. Install GNOME Files, Document Viewer, Text Editor or Calculator.".into(),
        );
    };
    let (id, label, class) = (app.id, app.label, app.class);
    let before = addresses();
    let ran = run_program(&app_program(id, app.names));
    // Whatever the program did, find the window it opened and close only that one.
    let opened = new_window(
        &before,
        Duration::from_secs(if ran.is_ok() { 3 } else { 0 }),
        |w| w.class.to_lowercase().contains(class),
    );
    let closed = opened.as_ref().map(close_window);
    match (ran, opened, closed) {
        (Ok((backend, _)), Some(w), Some(Ok(()))) => {
            let ui = backend.snapshot();
            let buttons = ui.nodes.iter().filter(|n| n.role == "button").count();
            Outcome::Passed(
                format!("Opened {label}, read its window and closed it."),
                format!(
                    "{id}, window {:?}: {} elements, {buttons} buttons",
                    w.title,
                    ui.nodes.len()
                ),
            )
        }
        (Ok(_), Some(_), Some(Err(e))) => failed(e, "Close the window yourself."),
        (Ok(_), None, _) | (Ok(_), Some(_), None) => failed(
            anyhow!("{id} showed up on the accessibility bus, but Hyprland lists no new window for it"),
            "Close the window yourself if one opened.",
        ),
        (Err(e), opened, _) => failed(
            e.context(if opened.is_some() {
                format!("{id} opened, but its window could not be read (closed it again)")
            } else {
                format!("{id} did not open")
            }),
            FIX,
        ),
    }
}

/// Outside Hyprland the demo cannot tell which window it opened, so it only reads.
fn read_active_window() -> Outcome {
    match LinuxBackend::new(None) {
        Ok(b) if b.snapshot().unavailable || b.snapshot().nodes.is_empty() => {
            Outcome::Skipped("Needs Hyprland, or an open window that can be read.".into())
        }
        Ok(b) => Outcome::Passed(
            "Read the active window. Opening and closing an app needs Hyprland.".into(),
            format!(
                "window {:?}: {} elements",
                b.snapshot().window.as_deref().unwrap_or("?"),
                b.snapshot().nodes.len()
            ),
        ),
        Err(e) => failed(
            e.context("cannot reach the accessibility bus"),
            "Look at the line Screen reading in parachute doctor.",
        ),
    }
}

fn tmux(args: &[&str]) -> Result<String> {
    // This may start the tmux server the agent's own shell runs under later.
    let out = parachute_linux::child::command("tmux")
        .args(args)
        .stdin(Stdio::null())
        .output()?;
    if !out.status.success() {
        bail!(
            "tmux {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// A tmux session of the demo's own, killed when dropped.
struct OwnSession(String);

impl Drop for OwnSession {
    fn drop(&mut self) {
        let _ = tmux(&["kill-session", "-t", &self.0]);
    }
}

fn wait_for(timeout: Duration, mut done: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + timeout;
    loop {
        if done() {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(80));
    }
}

fn keyboard_step() -> Outcome {
    const FIX: &str = "Look at the line Keyboard in parachute doctor. The test expects a US keyboard layout.";
    if !hypr::detected() {
        return Outcome::Skipped("Needs Hyprland, to be sure the keys go to the test's own window.".into());
    }
    if !terminal::available() {
        return Outcome::Skipped("Needs tmux.".into());
    }
    let launcher = if which("omarchy-launch-terminal") {
        "omarchy-launch-terminal -e"
    } else if which("xdg-terminal-exec") {
        "xdg-terminal-exec"
    } else {
        return Outcome::Skipped(
            "Needs omarchy-launch-terminal or xdg-terminal-exec to open a terminal.".into(),
        );
    };
    let session = OwnSession(format!("parachute-selftest-{}", std::process::id()));
    let before = addresses();
    let opened = (|| -> Result<hypr::Window> {
        tmux(&["new-session", "-d", "-s", &session.0, "-x", "120", "-y", "30"])?;
        // The compositor starts the terminal, so it lands in the session even when
        // this command runs from SSH or a key binding.
        hypr::dispatch(&Dispatch::Exec {
            cmd: format!("{launcher} tmux attach -t {}", session.0),
            rule: None,
        })?;
        let attached = wait_for(Duration::from_secs(10), || {
            tmux(&["list-clients", "-t", &session.0]).is_ok_and(|c| !c.trim().is_empty())
        });
        if !attached {
            bail!("no terminal window attached to the test session within 10 s");
        }
        new_window(&before, Duration::from_secs(5), |_| true)
            .context("the terminal attached, but Hyprland lists no new window")
    })();
    let window = match opened {
        Ok(w) => w,
        Err(e) => {
            // Close a window that did open before the failure.
            if let Some(w) = new_window(&before, Duration::ZERO, |_| true) {
                let _ = close_window(&w);
            }
            return failed(e, FIX);
        }
    };
    let typed = type_into(&window, &session.0);
    let closed = close_window(&window);
    match (typed, closed) {
        (Ok(detail), Ok(())) => {
            Outcome::Passed("Typed into a terminal and read the text back.".into(), detail)
        }
        (Ok(_), Err(e)) => failed(e, "Close the test terminal yourself."),
        (Err(e), _) => failed(e, FIX),
    }
}

/// True when the demo's window is the focused one.
fn focused(window: &hypr::Window) -> bool {
    hypr::active_window().is_some_and(|w| w.address == window.address)
}

/// Type an `echo` into the demo's terminal window through the same route the
/// agent uses, and read the result from its tmux session.
fn type_into(window: &hypr::Window, session: &str) -> Result<String> {
    hypr::dispatch(&Dispatch::Focus(window.selector()))?;
    if !wait_for(Duration::from_secs(3), || focused(window)) {
        bail!("typed nothing: the test window did not get the focus");
    }
    let (a, b) = sum_parts();
    let marker = format!("parachute-typed-{}", a + b);
    let mut backend = LinuxBackend::new(None).context("cannot reach the accessibility bus")?;
    for press_enter in [false, true] {
        backend.refresh();
        let ui = backend.snapshot();
        let name = ui
            .window
            .clone()
            .or_else(|| ui.app.clone())
            .context("typed nothing: the focused window has no name")?;
        // The runtime checks the window name; this checks it is really ours.
        if !focused(window) {
            bail!("stopped typing: the focus left the test window");
        }
        let effect = if press_enter {
            Effect::Key {
                window: name,
                chord: "Enter".into(),
            }
        } else {
            Effect::Type {
                window: name,
                text: format!("echo parachute-typed-$(({a}+{b}))"),
            }
        };
        if backend.dispatch(effect).is_err() {
            let why = backend.log.last().map(|l| l.note.clone()).unwrap_or_default();
            bail!("the keyboard did not work: {why}");
        }
    }
    let route = backend
        .log
        .first()
        .map(|l| l.note.clone())
        .unwrap_or_else(|| "keyboard".into());
    let seen = wait_for(Duration::from_secs(4), || {
        tmux(&["capture-pane", "-p", "-J", "-t", session]).is_ok_and(|out| out.contains(&marker))
    });
    if !seen {
        bail!("typed an echo with {route}, but {marker} did not appear in the test terminal");
    }
    Ok(format!(
        "typed an echo into its own terminal with {route} and read back {marker}"
    ))
}

/// The sentence of the voice step.
const SENTENCE: &str = "Parachute is ready.";

fn voice_step() -> Outcome {
    use parachute_voice::speaker::AudioOut;
    const FIX: &str = "Look at the voice lines in parachute doctor.";
    let tts = match parachute_voice::tts::from_env() {
        Ok(Some(t)) => t,
        Ok(None) => {
            return Outcome::Skipped(
                "No voice yet. Add a speech server or an ElevenLabs key in Settings → Voice.".into(),
            );
        }
        Err(e) => return failed(e, FIX),
    };
    let spoken = (|| -> Result<(usize, u32)> {
        let first = std::sync::Arc::new(std::sync::Mutex::new(None));
        let mut player = parachute_voice::device::Player::open(first).context("no audio output")?;
        let (mut samples, mut rate, mut play_error) = (0usize, 0u32, None);
        tts.speak(SENTENCE, &mut |r, s| {
            samples += s.len();
            rate = r;
            match player.play(r, s) {
                Ok(()) => true,
                Err(e) => {
                    play_error = Some(e);
                    false
                }
            }
        })?;
        if let Some(e) = play_error {
            return Err(e.context("playback failed"));
        }
        if samples == 0 {
            bail!("the speech backend sent no audio");
        }
        player.drain();
        Ok((samples, rate))
    })();
    match spoken {
        Ok((samples, rate)) => Outcome::Passed(
            format!("Said “{}”", SENTENCE),
            format!(
                "{}, {:.1} s of audio",
                tts.name(),
                samples as f64 / f64::from(rate.max(1))
            ),
        ),
        Err(e) => failed(e, FIX),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use parachute_core::mock::Mock;

    #[test]
    fn the_built_in_programs_are_valid() {
        let (src, marker) = terminal_program(40_000, 2);
        assert_eq!(marker, "parachute-selftest-40002");
        assert!(
            !src.contains(&marker) || src.matches(&marker).count() == 2,
            "{src}"
        );
        assert!(src.contains("$((40000+2))"));
        Program::parse(&src).unwrap();
        for app in &APPS {
            Program::parse(&app_program(app.id, app.names)).unwrap();
        }
    }

    #[test]
    fn the_expected_output_is_not_in_the_typed_command() {
        let (a, b) = sum_parts();
        let (src, marker) = terminal_program(a, b);
        let v: serde_json::Value = serde_json::from_str(&src).unwrap();
        let command = v["steps"][0]["shell"].as_str().unwrap();
        assert!(!command.contains(&marker), "{command} contains {marker}");
        assert!((11_000..100_000).contains(&(a + b)));
    }

    #[test]
    fn the_terminal_program_fails_without_the_output() {
        // A backend whose terminal never prints: the wait must time out, not pass.
        let (src, _) = terminal_program(1, 2);
        let program = Program::parse(&src).unwrap();
        let mut session = Session::new(&program, Mock::default());
        assert!(session.run().is_err());
    }

    #[test]
    fn errors_become_sentences() {
        assert_eq!(sentence("tmux is not installed"), "Tmux is not installed.");
        assert_eq!(sentence("It ended."), "It ended.");
        assert_eq!(sentence(""), "");
    }

    #[test]
    fn steps_have_distinct_ids() {
        let ids: BTreeSet<&str> = Step::ALL.iter().map(|s| s.id()).collect();
        assert_eq!(ids.len(), Step::ALL.len());
    }
}
