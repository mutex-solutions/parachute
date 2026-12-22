//! The agent's own terminal: a tmux session named `parachute`. Commands are sent
//! with `send-keys` and the output is read back as text with `capture-pane`,
//! so the model reads results instead of pixels. `parachute terminal` attaches
//! a visible terminal window to it.
use anyhow::{Result, bail};
use std::process::{Command, Stdio};

pub const SESSION: &str = "parachute";

fn tmux(args: &[&str]) -> Result<String> {
    let out = Command::new("tmux").args(args).stdin(Stdio::null()).output()?;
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

/// Type a command line and press Enter.
pub fn run(command: &str) -> Result<()> {
    ensure()?;
    tmux(&["send-keys", "-t", SESSION, "-l", command])?;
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
    let launched = Command::new("omarchy-launch-terminal")
        .arg("-e")
        .args(attach)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok()
        || Command::new("xdg-terminal-exec")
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
