//! The agent's own terminal: a tmux session named `parachute`. Commands are sent
//! as a paste and the output is read back as text with `capture-pane`,
//! so the model reads results instead of pixels. `parachute terminal` attaches
//! a visible terminal window to it.
use crate::child::command;
use anyhow::{Result, bail};
use parachute_core::agent::shell_line::has_control_char;
use std::io::Write;
use std::process::Stdio;

pub const SESSION: &str = "parachute";
/// The session by its exact name. A bare name also matches one that only starts with it, so
/// commands ended up in the user's own `parachute-lab` session.
const EXACT: &str = "=parachute";
/// The same where tmux expects a window or a pane: without the colon it would look for one of that name
/// and then fall back to the start of a session's name after all.
const EXACT_WINDOWS: &str = "=parachute:";

/// `git log` and others open `less`, where the next command is read as key presses and `!` or `|`
/// starts a program: `echo ! mv a b` would run `mv`. This turns those keys off.
const PAGER_ENV: [&str; 2] = ["-e", "LESSSECURE=1"];

fn tmux(args: &[&str]) -> Result<String> {
    let out = command("tmux").args(args).stdin(Stdio::null()).output()?;
    if !out.status.success() {
        bail!(
            "tmux {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

pub fn available() -> bool {
    command("tmux")
        .arg("-V")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

pub fn ensure() -> Result<()> {
    if !exists() {
        create(&[])?;
        wait_for_prompt();
    }
    Ok(())
}

fn create(server: &[&str]) -> Result<()> {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/".into());
    let mut new = server.to_vec();
    new.extend(["new-session", "-d", "-s", SESSION, "-x", "200", "-y", "50"]);
    new.extend(["-c", &home, PAGER_ENV[0], PAGER_ENV[1]]);
    tmux(&new)?;
    // tmux reads this target as a pane, so without the colon it looks for a window of that name.
    let mut history = server.to_vec();
    history.extend(["set-option", "-t", EXACT_WINDOWS, "history-limit", "5000"]);
    tmux(&history).map(drop)
}

/// The agent's pane, by its id: the oldest one of the session. The user may open more windows in
/// it, and the session's *current* pane would then be theirs.
fn pane(server: &[&str]) -> Result<Pane> {
    let mut list = server.to_vec();
    list.extend([
        "list-panes",
        "-s",
        "-t",
        EXACT_WINDOWS,
        "-F",
        "#{pane_id} #{pane_in_mode}",
    ]);
    let out = tmux(&list)?;
    out.lines()
        .filter_map(|l| {
            let (id, mode) = l.split_once(' ')?;
            let number: u64 = id.strip_prefix('%')?.parse().ok()?;
            Some((number, id.to_string(), mode != "0"))
        })
        .min()
        .map(|(_, id, in_mode)| Pane { id, in_mode })
        .ok_or_else(|| anyhow::anyhow!("the {SESSION} tmux session has no pane"))
}

struct Pane {
    id: String,
    /// Scrolled up (tmux copy mode): keys go to tmux, not to the shell.
    in_mode: bool,
}

/// The pane, with copy mode ended, so that it takes a command.
fn ready_pane(server: &[&str]) -> Result<String> {
    let pane = pane(server)?;
    if pane.in_mode {
        let mut cancel = server.to_vec();
        cancel.extend(["send-keys", "-t", &pane.id, "-X", "cancel"]);
        tmux(&cancel)?;
    }
    Ok(pane.id)
}

fn screen(pane: &str) -> String {
    tmux(&["capture-pane", "-p", "-t", pane]).unwrap_or_default()
}

/// A shell that is still starting drops or garbles keys sent to it (the first command of a run
/// arrived as "ate '+%A'" instead of "date '+%A'", and the planner needed a second model call to
/// notice and repeat it). So a new session is used only once its prompt is on screen.
fn wait_for_prompt() {
    let start = std::time::Instant::now();
    while start.elapsed() < std::time::Duration::from_millis(2500) {
        let shown = pane(&[]).map(|p| screen(&p.id)).unwrap_or_default();
        if !shown.trim().is_empty() {
            // The prompt is drawn a moment before the line editor reads keys.
            std::thread::sleep(std::time::Duration::from_millis(120));
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
}

/// Gives a quick command (`date`, `ls`, `git status`) the moment it needs to print, so its
/// output is on the screen the planner sees next. Without this the next look came a few
/// milliseconds after Enter, showed only the command line, and the planner spent a model call
/// running the command again. Ends as soon as the pane has changed and then stood still for
/// one poll; a command that prints nothing or runs long costs at most [`SETTLE_MAX`].
fn settle(pane: &str, typed: &str) {
    const SETTLE_MAX: std::time::Duration = std::time::Duration::from_millis(350);
    let start = std::time::Instant::now();
    let mut last = typed.to_string();
    let mut changed = false;
    while start.elapsed() < SETTLE_MAX {
        std::thread::sleep(std::time::Duration::from_millis(25));
        let now = screen(pane);
        if changed && now == last {
            return;
        }
        changed = changed || now != typed;
        last = now;
    }
}

pub fn exists() -> bool {
    tmux(&["has-session", "-t", EXACT]).is_ok()
}

/// Puts `command` on the shell's command line exactly as it is. `send-keys` would drop a `;` at
/// the end, take a leading `-` for an option and press Tab for a tab. The text is pasted instead,
/// marked as a paste (`-p`), so that the line editor inserts it and acts on nothing in it.
fn type_line(server: &[&str], pane: &str, command: &str) -> Result<()> {
    const BUFFER: &str = "parachute-command";
    let mut load = crate::child::command("tmux")
        .args(server)
        .args(["load-buffer", "-b", BUFFER, "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    // Taken, so that it is closed before the wait.
    if let Some(mut stdin) = load.stdin.take() {
        stdin.write_all(command.as_bytes())?;
    }
    if !load.wait()?.success() {
        bail!("tmux load-buffer failed");
    }
    let mut paste = server.to_vec();
    paste.extend(["paste-buffer", "-p", "-d", "-b", BUFFER, "-t", pane]);
    tmux(&paste).map(drop)
}

/// Type a command line and press Enter.
pub fn run(command: &str) -> Result<()> {
    // The policy refuses these too; here they are the last thing before the shell.
    if has_control_char(command) {
        bail!("the command holds control characters");
    }
    ensure()?;
    let pane = ready_pane(&[])?;
    type_line(&[], &pane, command)?;
    let typed = screen(&pane);
    tmux(&["send-keys", "-t", &pane, "Enter"])?;
    settle(&pane, &typed);
    Ok(())
}

/// The last `lines` lines of the session, trailing blank lines removed.
pub fn capture(lines: u32) -> Option<String> {
    let pane = pane(&[]).ok()?;
    capture_from(&[], &pane.id, lines)
}

fn capture_from(server: &[&str], pane: &str, lines: u32) -> Option<String> {
    let start = format!("-{lines}");
    let mut capture = server.to_vec();
    capture.extend(["capture-pane", "-p", "-J", "-t", pane, "-S", &start]);
    let text = tmux(&capture).ok()?;
    // tmux starts that many lines above the screen, so this holds up to a screenful more.
    let shown: Vec<&str> = text.trim_end().lines().collect();
    let first = shown.len().saturating_sub(lines as usize);
    Some(shown[first..].join("\n"))
}

/// `screen` without the command lines the agent typed. They stand there before anything ran, so
/// `make; echo DONE-1` would answer a wait for the output `DONE-1` at once.
pub fn without_typed(screen: &str, commands: &[String]) -> String {
    let squeeze = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let lines: Vec<&str> = screen.lines().collect();
    let shown: Vec<String> = lines.iter().map(|l| squeeze(l)).collect();
    // The prompt, if any, stands before the typed text.
    let typed_on = |line: &str, typed: &str| {
        line.strip_suffix(typed)
            .is_some_and(|before| !before.ends_with(|c: char| c.is_alphanumeric() || c == '_' || c == '-'))
    };
    let mut echo = vec![false; lines.len()];
    for command in commands {
        let typed: Vec<String> = command.lines().map(squeeze).collect();
        if typed.first().is_none_or(String::is_empty) {
            continue;
        }
        for at in 0..shown.len() {
            let whole = shown
                .get(at..at + typed.len())
                .is_some_and(|part| part.iter().zip(&typed).all(|(line, typed)| typed_on(line, typed)));
            if whole {
                echo[at..at + typed.len()].fill(true);
            }
        }
    }
    let kept = lines.iter().zip(&echo).filter(|(_, echo)| !**echo);
    kept.map(|(l, _)| *l).collect::<Vec<_>>().join("\n")
}

/// Open a visible terminal window attached to the session (Omarchy launcher if present).
pub fn show() -> Result<()> {
    ensure()?;
    let attach = ["tmux", "attach", "-t", SESSION];
    let launched = command("omarchy-launch-terminal")
        .arg("-e")
        .args(attach)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok()
        || command("xdg-terminal-exec")
            .args(attach)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok();
    if !launched {
        bail!("no terminal launcher found; attach yourself with: tmux attach -t {SESSION}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bash session of the test's own, on its own tmux server. Closed when dropped.
    struct Bash(std::path::PathBuf);

    impl Bash {
        fn start(name: &str) -> Option<Self> {
            if !available() {
                eprintln!("skipped: tmux is not installed");
                return None;
            }
            // A socket path must stay under 108 bytes, so it is not in the target folder.
            let base = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, Into::into);
            let dir = base.join(format!("parachute-test-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let bash = Self(dir);
            let dir = bash.0.to_str().unwrap();
            bash.tmux(&[
                "-f",
                "/dev/null",
                "new-session",
                "-d",
                "-s",
                SESSION,
                "-c",
                dir,
                PAGER_ENV[0],
                PAGER_ENV[1],
                "bash --norc",
            ]);
            bash.wait_for("$");
            Some(bash)
        }
        /// Waits up to five seconds until `text` is on the screen.
        fn wait_for(&self, text: &str) -> bool {
            (0..100).any(|_| {
                std::thread::sleep(std::time::Duration::from_millis(50));
                self.tmux(&["capture-pane", "-p", "-t", SESSION]).contains(text)
            })
        }
        fn pane(&self) -> String {
            ready_pane(&["-S", &self.socket()]).unwrap()
        }
        fn enter(&self) {
            self.tmux(&["send-keys", "-t", &self.pane(), "Enter"]);
        }
        fn socket(&self) -> String {
            self.0.join("s").to_str().unwrap().to_string()
        }
        fn tmux(&self, args: &[&str]) -> String {
            let socket = self.socket();
            let mut all = vec!["-S", socket.as_str()];
            all.extend(args);
            tmux(&all).unwrap()
        }
        /// Runs `command` with its output in a file, and returns that output.
        fn output_of(&self, command: &str) -> String {
            let socket = self.socket();
            type_line(&["-S", &socket], &self.pane(), command).unwrap();
            self.enter();
            let done = self.0.join("done");
            type_line(&["-S", &socket], &self.pane(), "touch done").unwrap();
            self.enter();
            for _ in 0..100 {
                if done.exists() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            std::fs::remove_file(done).unwrap();
            std::fs::read_to_string(self.0.join("out")).unwrap_or_default()
        }
    }
    impl Drop for Bash {
        fn drop(&mut self) {
            let _ = tmux(&["-S", &self.socket(), "kill-server"]);
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// sec-deps-fable #20: the shell gets exactly the approved text.
    #[test]
    fn the_shell_receives_the_command_unchanged() {
        let Some(bash) = Bash::start("exact") else { return };
        let find = "find . -maxdepth 0 -fprint out -exec echo {} \\;";
        assert_eq!(bash.output_of(find), ".\n");
        assert!(
            bash.tmux(&["capture-pane", "-p", "-t", SESSION])
                .contains("echo {} \\;")
        );
        assert_eq!(bash.output_of("printf '%s' 'a\tb;' > out;"), "a\tb;");
        assert_eq!(bash.output_of("cat > out <<'E'\n\tx;\nE"), "\tx;\n");
        // Not taken for a tmux flag: the shell itself says there is no such command.
        bash.output_of("-n x");
        assert!(
            bash.tmux(&["capture-pane", "-p", "-t", SESSION])
                .contains("-n: command not found")
        );
    }

    /// sec-deps-fable #2: a pager left open by `git log` does not run what is typed next.
    #[test]
    fn a_pager_in_the_session_starts_no_program() {
        let has_less = command("less").arg("-V").stdout(Stdio::null()).status();
        if !has_less.is_ok_and(|s| s.success()) {
            eprintln!("skipped: less is not installed");
            return;
        }
        let Some(bash) = Bash::start("pager") else { return };
        std::fs::write(bash.0.join("long"), "line\n".repeat(500)).unwrap();
        let socket = bash.socket();
        type_line(&["-S", &socket], &bash.pane(), "less long").unwrap();
        bash.tmux(&["send-keys", "-t", SESSION, "Enter"]);
        assert!(bash.wait_for("line\nline"));
        // `!` asks for a command to run, unless that is turned off.
        type_line(&["-S", &socket], &bash.pane(), "!").unwrap();
        let screen = || bash.tmux(&["capture-pane", "-p", "-t", SESSION]);
        assert!(bash.wait_for("not available"), "{}", screen());
    }

    /// hunt-linux-fable #1: a session whose name only starts with ours is not ours.
    #[test]
    fn another_session_with_our_name_as_prefix_is_left_alone() {
        let Some(bash) = Bash::start("prefix") else { return };
        let socket = bash.socket();
        bash.tmux(&["rename-session", "-t", SESSION, "parachute-lab"]);
        assert!(tmux(&["-S", &socket, "has-session", "-t", EXACT]).is_err());
        assert!(pane(&["-S", &socket]).is_err());
        // With both open, the panes are told apart.
        bash.tmux(&[
            "-f",
            "/dev/null",
            "new-session",
            "-d",
            "-s",
            SESSION,
            "bash --norc",
        ]);
        let theirs = bash.tmux(&["list-panes", "-s", "-t", "=parachute-lab", "-F", "#{pane_id}"]);
        assert_ne!(bash.pane(), theirs.trim());
    }

    /// The first command of a new tmux server failed with "no such session: =parachute".
    #[test]
    fn a_new_session_is_set_up_without_an_error() {
        let Some(bash) = Bash::start("fresh") else { return };
        let socket = bash.socket();
        let server = ["-S", socket.as_str()];
        // Another session keeps the server, and its name only starts with ours.
        bash.tmux(&["rename-session", "-t", SESSION, "parachute-lab"]);
        create(&server).unwrap();
        let limit = |session: &str| bash.tmux(&["show-options", "-t", session, "-v", "history-limit"]);
        assert_eq!(limit(EXACT_WINDOWS).trim(), "5000");
        assert_eq!(limit("=parachute-lab:").trim(), "");
        assert!(pane(&server).is_ok());
    }

    /// cross-linux-opus E: scrolled up (copy mode), and with a second window in front.
    #[test]
    fn a_scrolled_or_covered_pane_still_gets_the_command() {
        let Some(bash) = Bash::start("scrolled") else {
            return;
        };
        let ours = bash.pane();
        bash.tmux(&["copy-mode", "-t", &ours]);
        assert_eq!(bash.output_of("echo one > out"), "one\n");
        bash.tmux(&["new-window", "-t", EXACT_WINDOWS, "cat"]);
        assert_eq!(bash.pane(), ours);
        assert_eq!(bash.output_of("echo two > out"), "two\n");
    }

    /// cross-linux-astra new #4.
    #[test]
    fn capture_returns_no_more_lines_than_asked() {
        let Some(bash) = Bash::start("lines") else { return };
        let socket = bash.socket();
        bash.output_of("seq -f 'line-%03g' 150");
        let text = capture_from(&["-S", &socket], &bash.pane(), 60).unwrap();
        assert_eq!(text.lines().count(), 60, "{text}");
        assert!(text.contains("line-150") && !text.contains("line-080"), "{text}");
    }

    /// cross-linux-opus A: the marker in the typed line is not the marker in the output.
    #[test]
    fn a_typed_marker_is_not_output() {
        let typed = ["sleep 4; echo DONE-1".to_string()];
        let running = "~ ❯ sleep 4; echo DONE-1";
        assert!(!without_typed(running, &typed).contains("DONE-1"));
        let done = format!("{running}\nDONE-1\n~ ❯");
        assert_eq!(without_typed(&done, &typed), "DONE-1\n~ ❯");
        // Several lines, as bash shows them and as a pasted block.
        let typed = ["cat > f <<E\n\tDONE-2\nE".to_string()];
        for screen in [
            "$ cat > f <<E\n>       DONE-2\n> E",
            "$ cat > f <<E\n        DONE-2\nE",
        ] {
            assert_eq!(without_typed(screen, &typed), "", "{screen}");
        }
        // The end of a word is no command line.
        assert_eq!(without_typed("tools\n$ ls", &["ls".to_string()]), "tools");
    }

    /// The same on a real screen, with a line longer than the pane is wide.
    #[test]
    fn a_wrapped_command_line_is_still_recognised() {
        let Some(bash) = Bash::start("wrapped") else {
            return;
        };
        let socket = bash.socket();
        let command = format!("sleep 1; : {}; echo DONE-7", "word ".repeat(60));
        type_line(&["-S", &socket], &bash.pane(), &command).unwrap();
        bash.enter();
        assert!(bash.wait_for("echo DONE-7"));
        let read = || {
            let text = capture_from(&["-S", &socket], &bash.pane(), 60).unwrap();
            without_typed(&text, std::slice::from_ref(&command))
        };
        assert!(!read().contains("DONE-7"), "{}", read());
        let seen = (0..100).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(50));
            read().contains("DONE-7")
        });
        assert!(seen, "{}", read());
    }

    /// sec-deps-fable #4: nothing that acts as a key press reaches the shell.
    #[test]
    fn control_characters_never_reach_the_shell() {
        for command in [
            "echo \u{15}mv a b",
            "echo x\u{f}mv a b",
            "ls \u{1b}[201~",
            "ls\rmv a b",
        ] {
            assert!(run(command).is_err(), "{command:?}");
        }
    }
}
