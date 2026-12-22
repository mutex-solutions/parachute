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
    /// Close the assistant (the same as Talk while it is open; for scripts)
    Quit,
}

/// The rows: glyph (Nerd Font), label, action.
const ROWS: &[(&str, &str, Action)] = &[
    ("\u{f036c}", "Talk to Parachute", Action::Talk),
    ("\u{f04db}", "Stop", Action::Stop),
    ("\u{f0493}", "Settings", Action::Settings),
    ("\u{f0e1e}", "Self-test", Action::Selftest),
    ("\u{f02d7}", "Help", Action::Help),
];

/// What the Talk row says while the assistant is open (the same action toggles it).
const CLOSE_LABEL: &str = "Close Parachute";

const DOCS_URL: &str = "https://github.com/mutex-solutions/parachute#readme";

fn on_path(bin: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(bin).is_file()))
}

/// This binary, to run its other subcommands.
fn me() -> Command {
    Command::new(std::env::current_exe().unwrap_or_else(|_| "parachute".into()))
}

/// The rows to show, top to bottom. While it works, Stop is the first: the menu opens with
/// its first row selected, so Enter stops.
fn rows(busy: bool, open: bool) -> Vec<(&'static str, &'static str, Action)> {
    let mut rows: Vec<_> = ROWS
        .iter()
        .filter(|r| busy || r.2 != Action::Stop)
        .map(|(glyph, label, action)| match action {
            Action::Talk if open => ("\u{f0156}", CLOSE_LABEL, *action),
            _ => (*glyph, *label, *action),
        })
        .collect();
    rows.sort_by_key(|r| r.2 != Action::Stop);
    rows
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
        .map(|c| parachute_config::keys::pretty(&c.get("keys.toggle")))
        .unwrap_or_default();
    // With nothing running there is nothing to stop: the row is left out.
    let busy = !matches!(
        super::state::current().state,
        super::state::State::Idle | super::state::State::Done | super::state::State::Error
    );
    let hint = |a: Action| match a {
        Action::Talk => toggle.as_str(),
        Action::Stop => "Esc",
        _ => "",
    };
    // With the assistant open, the Talk row closes it: say so.
    let open = super::state::ask_pill().is_some();
    let rows = rows(busy, open);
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
        for (glyph, label, action) in &rows {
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
        for (glyph, label, _) in &rows {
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

/// Wait up to three seconds for the assistant to answer on its socket.
pub(crate) fn came_up() -> bool {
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

/// Parachute's mark as a file, in the theme's accent colour, for notifications.
fn icon() -> Option<std::path::PathBuf> {
    const SVG: &str = include_str!("../../assets/parachute.svg");
    let follow = parachute_config::Config::load().map_or(true, |c| c.get_bool("look.follow_theme"));
    let accent = parachute_config::Theme::current(follow).accent.hex();
    let dir = super::state::runtime_dir();
    std::fs::create_dir_all(&dir).ok()?;
    let file = dir.join("icon.svg");
    std::fs::write(&file, SVG.replace("#ACCENT", &accent)).ok()?;
    Some(file)
}

/// A desktop notification (and a line on stderr, for a terminal). With `page`, it has a
/// button that opens that page of the Settings window; a small helper process waits for the
/// click, so this returns at once.
pub(crate) fn tell(title: &str, body: &str, page: Option<&str>) {
    eprintln!("parachute: {title}. {body}");
    let mut args = vec!["--app-name=Parachute".to_string()];
    if let Some(file) = icon() {
        args.push(format!("--icon={}", file.display()));
    }
    let mut cmd = match page {
        None => Command::new("notify-send"),
        Some(page) => {
            // $0: this program, $1: the page, the rest: notify-send's arguments.
            args.push("--action=open=Open Settings".into());
            let mut sh = Command::new("sh");
            sh.arg("-c")
                .arg(
                    r#"page=$1; shift; [ "$(notify-send "$@")" = open ] && exec "$0" settings --page "$page""#,
                )
                .arg(std::env::current_exe().unwrap_or_else(|_| "parachute".into()))
                .arg(page);
            sh
        }
    };
    let _ = cmd
        .args(args)
        .args(["--", title, body])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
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
        // `parachute assistant` says so itself (a notification) when it cannot start.
        Action::Talk => first_known(&[&["assistant", "toggle"], &["listen", "--once"]]),
        Action::Stop => first_known(&[&["stop"], &["listen", "--stop"]]),
        Action::Quit => {
            first_known(&[&["assistant", "close"], &["listen", "--stop"]])?;
            let _ = std::fs::remove_file(super::state::state_file());
            Ok(())
        }
        Action::Settings => super::settings(None),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rows_fit_what_is_going_on() {
        let labels = |busy, open| rows(busy, open).iter().map(|r| r.1).collect::<Vec<_>>();
        assert_eq!(
            labels(false, false),
            ["Talk to Parachute", "Settings", "Self-test", "Help"]
        );
        assert_eq!(labels(true, true)[..2], ["Stop", CLOSE_LABEL]);
        assert_eq!(labels(false, true)[0], CLOSE_LABEL);
    }
}
