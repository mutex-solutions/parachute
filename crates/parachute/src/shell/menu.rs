//! `parachute menu`: the bar item's right-click menu, and its actions as commands.
//!
//! The menu is drawn by the desktop's own menu, so it looks like every other menu there:
//! `omarchy-menu-select` on Omarchy 4 (the shell's menu), else walker, fuzzel, wofi or rofi
//! in dmenu mode.

use anyhow::{Context, Result, bail};
use std::io::Write;
use std::process::{Command, Stdio};

/// What the menu can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Action {
    /// Open the assistant and listen (or close it)
    Talk,
    /// Stop what Parachute is doing
    Stop,
    /// Open the Settings window
    Settings,
    /// Run the self-test (no AI needed)
    Selftest,
    /// Open the docs
    Help,
    /// Close the assistant
    Quit,
}

/// The rows: glyph (Nerd Font), label, action.
const ROWS: &[(&str, &str, Action)] = &[
    ("\u{f036c}", "Talk to Parachute", Action::Talk),
    ("\u{f04db}", "Stop", Action::Stop),
    ("\u{f0493}", "Settings…", Action::Settings),
    ("\u{f0e1e}", "Self-test", Action::Selftest),
    ("\u{f02d7}", "Help", Action::Help),
    ("\u{f0156}", "Quit", Action::Quit),
];

/// What the Talk row says while the assistant is open (the same action toggles it).
const CLOSE_LABEL: &str = "Close assistant";

const DOCS_URL: &str = "https://github.com/mutex-solutions/parachute#readme";

fn on_path(bin: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(bin).is_file()))
}

/// This binary, to run its other subcommands.
fn me() -> Command {
    Command::new(std::env::current_exe().unwrap_or_else(|_| "parachute".into()))
}

/// Show the menu and return the chosen action. `None`: dismissed.
fn pick() -> Result<Option<Action>> {
    let by_label = |label: &str| {
        if label.contains(CLOSE_LABEL) {
            return Some(Action::Talk);
        }
        ROWS.iter().find(|r| label.contains(r.1)).map(|r| r.2)
    };
    // The keys, as a hint beside the rows they belong to.
    let toggle = parachute_config::Config::load()
        .map(|c| c.get("keys.toggle"))
        .unwrap_or_default();
    // Stop says so when there is nothing to stop.
    let busy = !matches!(
        super::state::current().state,
        super::state::State::Idle | super::state::State::Done | super::state::State::Error
    );
    let hint = |a: Action| match a {
        Action::Talk => toggle.as_str(),
        Action::Stop if busy => "Esc",
        Action::Stop => "nothing is running",
        _ => "",
    };
    if on_path("omarchy-menu-select") {
        let mut cmd = Command::new("omarchy-menu-select");
        // The shell's menu shows the prompt as its filter field's hint and appends "…"
        // to it. The title is a name, not an action: the line break puts that "…" on a
        // second line, which the one-line field does not show.
        cmd.arg("Parachute\n");
        // Omarchy's tools need this; a command started outside the session may lack it.
        if std::env::var_os("OMARCHY_PATH").is_none() {
            cmd.env("OMARCHY_PATH", "/usr/share/omarchy");
        }
        // With the assistant open, the first row closes it: say so.
        let open = super::state::ask_pill().is_some();
        for (glyph, label, action) in ROWS {
            let label = match action {
                Action::Talk if open => CLOSE_LABEL,
                _ => label,
            };
            match hint(*action) {
                "" => cmd.arg(format!("{glyph}\t{label}")),
                h => cmd.arg(format!("{glyph}\t{label}\t{h}")),
            };
        }
        let out = cmd
            .args(["--", "--width", "300"])
            .stderr(Stdio::null())
            .output()?;
        return Ok(by_label(&String::from_utf8_lossy(&out.stdout)));
    }
    let dmenus: &[(&str, &[&str])] = &[
        ("walker", &["--dmenu", "-p", "Parachute"]),
        ("fuzzel", &["--dmenu", "-p", "Parachute  "]),
        ("wofi", &["--dmenu", "-p", "Parachute"]),
        ("rofi", &["-dmenu", "-p", "Parachute"]),
    ];
    let Some((bin, args)) = dmenus.iter().find(|(b, _)| on_path(b)) else {
        bail!(
            "no menu program found (omarchy-menu-select, walker, fuzzel, wofi, rofi). \
             Use `parachute menu talk|stop|settings|selftest|help|quit`."
        );
    };
    let mut child = Command::new(bin)
        .args(*args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        for (glyph, label, _) in ROWS {
            writeln!(stdin, "{glyph}  {label}")?;
        }
    }
    let out = child.wait_with_output()?;
    Ok(by_label(&String::from_utf8_lossy(&out.stdout)))
}

/// Run the first of `tries` that this build knows. The argument parser answers an unknown
/// command with exit code 2, and then the next is tried: the on-screen assistant's command
/// first, then the `listen` fallback of a build without it.
fn first_known(tries: &[&[&str]]) -> Result<()> {
    for args in tries {
        let status = me().args(*args).stderr(Stdio::null()).status()?;
        if status.code() != Some(2) {
            break;
        }
    }
    Ok(())
}

/// Does this build have the on-screen assistant (`parachute assistant`)?
fn assistant_known() -> bool {
    me().args(["assistant", "status"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.code() != Some(2))
}

/// Wait up to three seconds for the assistant to answer on its socket.
fn came_up() -> bool {
    for _ in 0..12 {
        std::thread::sleep(std::time::Duration::from_millis(250));
        if super::state::ask_pill().is_some() {
            // It can come up and leave at once when its listening session fails.
            std::thread::sleep(std::time::Duration::from_millis(1200));
            return super::state::ask_pill().is_some();
        }
    }
    false
}

/// A desktop notification (and a line on stderr, for a terminal).
fn tell(title: &str, body: &str) {
    eprintln!("parachute: {title}. {body}");
    let _ = Command::new("notify-send")
        .args(["--app-name", "Parachute", title, body])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// A terminal that floats over the desktop and shows `command`.
fn in_terminal(command: &str) -> Result<()> {
    let hold = format!("{command}; echo; echo 'Press Enter to close.'; read _");
    let tries: &[(&str, &[&str])] = &[
        ("omarchy-launch-floating-terminal-with-presentation", &[]),
        ("xdg-terminal-exec", &["sh", "-c"]),
        ("foot", &["sh", "-c"]),
        ("alacritty", &["-e", "sh", "-c"]),
        ("kitty", &["sh", "-c"]),
    ];
    for (bin, args) in tries {
        if on_path(bin) {
            Command::new(bin).args(*args).arg(&hold).spawn()?;
            return Ok(());
        }
    }
    bail!("no terminal found to show `{command}`")
}

/// Do one action.
pub fn act(action: Action) -> Result<()> {
    match action {
        Action::Talk => {
            let was_open = super::state::ask_pill().is_some();
            first_known(&[&["assistant", "toggle"], &["listen", "--once"]])?;
            if !was_open && assistant_known() && !came_up() {
                tell(
                    "The assistant did not start",
                    "Most often no voice is set up. Open Settings → Voice, or run `parachute doctor`.",
                );
            }
            Ok(())
        }
        Action::Stop => first_known(&[&["stop"], &["listen", "--stop"]]),
        Action::Quit => {
            first_known(&[&["assistant", "close"], &["listen", "--stop"]])?;
            let _ = std::fs::remove_file(super::state::state_file());
            Ok(())
        }
        Action::Settings => super::settings(),
        Action::Selftest => {
            let exe = std::env::current_exe()?;
            in_terminal(&format!("'{}' demo", exe.display()))
        }
        Action::Help => {
            let local = [
                "/usr/share/doc/parachute/README.md",
                "/usr/local/share/doc/parachute/README.md",
            ]
            .iter()
            .find(|p| std::path::Path::new(p).exists());
            let target = local.map_or(DOCS_URL.to_string(), |p| (*p).to_string());
            Command::new("xdg-open")
                .arg(target)
                .spawn()
                .context("cannot run xdg-open")?;
            Ok(())
        }
    }
}

/// Run `parachute menu [action]`.
pub fn run(action: Option<Action>) -> Result<()> {
    match action {
        Some(a) => act(a),
        None => match pick()? {
            Some(a) => act(a),
            None => Ok(()),
        },
    }
}
