//! The agent's own terminal: a tmux session named `parachute`. Commands are sent
//! as a paste and the output is read back as text with `capture-pane`,
//! so the model reads results instead of pixels. `parachute terminal` attaches
//! a visible terminal window to it.
use anyhow::{Result, bail};
use parachute_config::store::command;
use parachute_core::agent::shell_line::has_control_char;
use std::io::Write;
use std::process::{Command, Stdio};

pub const SESSION: &str = "parachute";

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
    Command::new("tmux")
        .arg("-V")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

pub fn ensure() -> Result<()> {
    if tmux(&["has-session", "-t", SESSION]).is_err() {
        let home = std::env::var("HOME").unwrap_or_else(|_| "/".into());
        tmux(&[
            "new-session",
            "-d",
            "-s",
            SESSION,
            "-x",
            "200",
            "-y",
            "50",
            "-c",
            &home,
            PAGER_ENV[0],
            PAGER_ENV[1],
        ])?;
        tmux(&["set-option", "-t", SESSION, "history-limit", "5000"])?;
        wait_for_prompt();
    }
    Ok(())
}

/// A shell that is still starting drops or garbles keys sent to it (the first command of a run
/// arrived as "ate '+%A'" instead of "date '+%A'", and the planner needed a second model call to
/// notice and repeat it). So a new session is used only once its prompt is on screen.
fn wait_for_prompt() {
    let start = std::time::Instant::now();
    while start.elapsed() < std::time::Duration::from_millis(2500) {
        let shown = tmux(&["capture-pane", "-p", "-t", SESSION]).unwrap_or_default();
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
fn settle(typed: &str) {
    const SETTLE_MAX: std::time::Duration = std::time::Duration::from_millis(350);
    let start = std::time::Instant::now();
    let mut last = typed.to_string();
    let mut changed = false;
    while start.elapsed() < SETTLE_MAX {
        std::thread::sleep(std::time::Duration::from_millis(25));
        let now = tmux(&["capture-pane", "-p", "-t", SESSION]).unwrap_or_default();
        if changed && now == last {
            return;
        }
        changed = changed || now != typed;
        last = now;
    }
}

pub fn exists() -> bool {
    tmux(&["has-session", "-t", SESSION]).is_ok()
}

/// Puts `command` on the shell's command line exactly as it is. `send-keys` would drop a `;` at
/// the end, take a leading `-` for an option and press Tab for a tab. The text is pasted instead,
/// marked as a paste (`-p`), so that the line editor inserts it and acts on nothing in it.
fn type_line(server: &[&str], command: &str) -> Result<()> {
    const BUFFER: &str = "parachute-command";
    let mut load = Command::new("tmux")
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
    paste.extend(["paste-buffer", "-p", "-d", "-b", BUFFER, "-t", SESSION]);
    tmux(&paste).map(drop)
}

/// Type a command line and press Enter.
pub fn run(command: &str) -> Result<()> {
    // The policy refuses these too; here they are the last thing before the shell.
    if has_control_char(command) {
        bail!("the command holds control characters");
    }
    ensure()?;
    type_line(&[], command)?;
    let typed = tmux(&["capture-pane", "-p", "-t", SESSION]).unwrap_or_default();
    tmux(&["send-keys", "-t", SESSION, "Enter"])?;
    settle(&typed);
    Ok(())
}

/// The last `lines` lines of the session, trailing blank lines removed.
pub fn capture(lines: u32) -> Option<String> {
    if !exists() {
        return None;
    }
    let start = format!("-{lines}");
    let text = tmux(&["capture-pane", "-p", "-J", "-t", SESSION, "-S", &start]).ok()?;
    Some(text.trim_end().to_string())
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
            type_line(&["-S", &socket], command).unwrap();
            self.tmux(&["send-keys", "-t", SESSION, "Enter"]);
            let done = self.0.join("done");
            type_line(&["-S", &socket], "touch done").unwrap();
            self.tmux(&["send-keys", "-t", SESSION, "Enter"]);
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
        let has_less = Command::new("less").arg("-V").stdout(Stdio::null()).status();
        if !has_less.is_ok_and(|s| s.success()) {
            eprintln!("skipped: less is not installed");
            return;
        }
        let Some(bash) = Bash::start("pager") else { return };
        std::fs::write(bash.0.join("long"), "line\n".repeat(500)).unwrap();
        let socket = bash.socket();
        type_line(&["-S", &socket], "less long").unwrap();
        bash.tmux(&["send-keys", "-t", SESSION, "Enter"]);
        assert!(bash.wait_for("line\nline"));
        // `!` asks for a command to run, unless that is turned off.
        type_line(&["-S", &socket], "!").unwrap();
        let screen = || bash.tmux(&["capture-pane", "-p", "-t", SESSION]);
        assert!(bash.wait_for("not available"), "{}", screen());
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
