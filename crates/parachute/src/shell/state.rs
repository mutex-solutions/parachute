//! What Parachute is doing right now, for the bar item.
//!
//! Two sources, in this order:
//!
//! 1. The assistant on screen (the pill). It listens on `$XDG_RUNTIME_DIR/parachute/ui.sock`
//!    (`PARACHUTE_UI_SOCK` overrides) and answers one JSON line `{"type":"ping"}` with
//!    `{"type":"status","phase":"working"}` (`parachute_core::ui_event`). The bar item asks
//!    a few times a second while a pill is there.
//! 2. The state file `$XDG_RUNTIME_DIR/parachute/state.json`, one JSON object:
//!    `{"state":"listening","detail":"","pid":1234,"at":1798000000}`. Anything may write it
//!    (`parachute state set working "Opening Chromium"`). A file whose `pid` is gone, or
//!    that says `done` or `error` for longer than a few seconds, reads as idle.

use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The states the bar item can show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum State {
    Idle,
    Listening,
    Thinking,
    Working,
    /// Waiting for the user: a plan to confirm or a risky step to allow.
    Asking,
    Done,
    Error,
}

impl State {
    /// The word used in JSON, CSS classes and the state file.
    pub fn name(self) -> &'static str {
        match self {
            State::Idle => "idle",
            State::Listening => "listening",
            State::Thinking => "thinking",
            State::Working => "working",
            State::Asking => "asking",
            State::Done => "done",
            State::Error => "error",
        }
    }

    /// Parse a state word. Words other helpers use for the same thing are accepted.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "idle" | "hidden" | "dismissing" | "closed" | "ready" | "stopped" => State::Idle,
            "listening" | "opening" | "hearing" | "recording" => State::Listening,
            "thinking" | "heard" | "transcribing" | "planning" | "checking" => State::Thinking,
            "working" | "acting" | "running" | "speaking" => State::Working,
            "asking" | "approval" | "plan_check" | "paused" => State::Asking,
            "done" | "success" | "finished" => State::Done,
            "error" | "failed" | "not_done" => State::Error,
            _ => return None,
        })
    }
}

/// A state and a short line about it (the task, the step, the error).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub state: State,
    pub detail: String,
    /// It comes from an assistant on screen: Esc stops its work, and its key closes it.
    pub open: bool,
}

impl Status {
    pub fn idle() -> Self {
        Self {
            state: State::Idle,
            detail: String::new(),
            open: false,
        }
    }

    /// Read a status from one JSON object: `state` plus the first of `detail`, `text`,
    /// `message`, `task`.
    pub fn from_json(v: &Value) -> Option<Self> {
        let state = State::parse(v.get("state")?.as_str()?)?;
        let detail = ["detail", "text", "message", "task"]
            .iter()
            .find_map(|k| v.get(*k).and_then(Value::as_str))
            .unwrap_or("")
            .to_string();
        Some(Self {
            state,
            detail,
            open: false,
        })
    }
}

/// `$XDG_STATE_HOME/parachute`, or `~/.local/state/parachute`.
pub fn state_dir() -> Option<PathBuf> {
    let var = |n: &str| std::env::var_os(n).filter(|d| !d.is_empty()).map(PathBuf::from);
    var("XDG_STATE_HOME")
        .or_else(|| Some(var("HOME")?.join(".local/state")))
        .map(|d| d.join("parachute"))
}

/// `$XDG_RUNTIME_DIR/parachute`, or the state folder without a runtime directory.
pub fn runtime_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(dir).join("parachute");
    }
    state_dir().unwrap_or_else(|| PathBuf::from(".local/state/parachute"))
}

/// The socket of the assistant on screen (the same rule as `parachute_core::ui_event`).
pub fn ui_sock() -> PathBuf {
    match std::env::var_os("PARACHUTE_UI_SOCK").filter(|p| !p.is_empty()) {
        Some(p) => PathBuf::from(p),
        None => runtime_dir().join("ui.sock"),
    }
}

/// Ask the assistant on screen what it shows. `None`: no assistant is running.
pub fn ask_pill() -> Option<Status> {
    let mut stream = UnixStream::connect(ui_sock()).ok()?;
    stream.set_read_timeout(Some(Duration::from_millis(400))).ok()?;
    stream.set_write_timeout(Some(Duration::from_millis(400))).ok()?;
    stream.write_all(b"{\"type\":\"ping\"}\n").ok()?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    // The pill may send other lines first; the status is among the first few.
    for _ in 0..8 {
        line.clear();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let v: Value = serde_json::from_str(&line).ok()?;
        if v.get("type").and_then(Value::as_str) == Some("status") {
            let state = State::parse(v.get("phase")?.as_str()?)?;
            return Some(Status {
                state,
                detail: String::new(),
                open: true,
            });
        }
    }
    None
}

/// The status now: from the assistant on screen, else from the state file.
pub fn current() -> Status {
    ask_pill().unwrap_or_else(read_file)
}

/// The state file.
pub fn state_file() -> PathBuf {
    runtime_dir().join("state.json")
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// How long `done` and `error` stay on the bar before it goes back to idle.
const LINGER_S: u64 = 4;

/// Create `dir` if needed and close it to other users, also when an older version left it open.
pub fn private_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
}

/// Open (or create) a file only the user can read, also when it was readable by others before.
pub fn open_private(opts: &mut std::fs::OpenOptions, path: &Path) -> std::io::Result<std::fs::File> {
    let file = opts.create(true).mode(0o600).open(path)?;
    file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    Ok(file)
}

/// Write the state file (atomically). `pid` is the process whose life the state is tied to.
pub fn write(status: &Status, pid: Option<u32>) -> std::io::Result<()> {
    let dir = runtime_dir();
    private_dir(&dir)?;
    let body = serde_json::json!({
        "state": status.state.name(),
        "detail": status.detail,
        "pid": pid,
        "at": now(),
    });
    let tmp = dir.join(format!("state.json.{}", std::process::id()));
    let mut opts = std::fs::OpenOptions::new();
    open_private(opts.write(true).truncate(true), &tmp)?.write_all(body.to_string().as_bytes())?;
    std::fs::rename(tmp, state_file())
}

/// Marks one task in the state file, so the bar shows work that runs without the pill:
/// `working` while this process lives, then `done` or `error` for a few seconds.
/// A process that dies without [`RunMark::finish`] reads as idle (its pid is gone).
/// Failing to write is not an error: the bar is only a display.
pub struct RunMark;

impl RunMark {
    /// Write `working` with the task as the detail, tied to this process.
    pub fn start(task: &str) -> Self {
        let detail: String = task.chars().take(80).collect();
        let status = Status {
            state: State::Working,
            detail,
            open: false,
        };
        let _ = write(&status, Some(std::process::id()));
        RunMark
    }

    /// Write how it ended (`None`: it could not even start). No pid: the result outlives this
    /// process for a few seconds.
    pub fn finish(self, out: Option<&parachute_core::agent::Outcome>) {
        let state = match out {
            Some(o) if o.ok => State::Done,
            Some(o) if o.stopped() => State::Idle,
            _ => State::Error,
        };
        let status = Status {
            state,
            detail: match (state, out) {
                (State::Error, Some(o)) => o.user_text(),
                _ => String::new(),
            },
            open: false,
        };
        let _ = write(&status, None);
    }
}

/// Read the state file. Missing, unreadable or stale: idle.
pub fn read_file() -> Status {
    let Ok(text) = std::fs::read_to_string(state_file()) else {
        return Status::idle();
    };
    let Ok(v) = serde_json::from_str::<Value>(&text) else {
        return Status::idle();
    };
    let Some(status) = Status::from_json(&v) else {
        return Status::idle();
    };
    if let Some(pid) = v.get("pid").and_then(Value::as_u64)
        && !std::path::Path::new(&format!("/proc/{pid}")).exists()
    {
        return Status::idle();
    }
    let age = now().saturating_sub(v.get("at").and_then(Value::as_u64).unwrap_or(0));
    if matches!(status.state, State::Done | State::Error) && age > LINGER_S {
        return Status::idle();
    }
    status
}

/// Call `on_change` with the current status, then again every time it changes, or the
/// value of `stamp` changes (the caller's settings or theme). Returns when `on_change`
/// returns false (the reader went away).
pub fn follow(stamp: impl Fn() -> u64, mut on_change: impl FnMut(&Status) -> bool) {
    let mut last: Option<(Status, u64)> = None;
    loop {
        let now = (current(), stamp());
        if last.as_ref() != Some(&now) {
            if !on_change(&now.0) {
                return;
            }
            last = Some(now);
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_states_and_details() {
        let v = serde_json::json!({"state": "Working", "task": "open the browser"});
        let s = Status::from_json(&v).unwrap();
        assert_eq!(s.state, State::Working);
        assert_eq!(s.detail, "open the browser");
        assert_eq!(State::parse("recording"), Some(State::Listening));
        // The pill's phases.
        for (phase, state) in [
            ("hidden", State::Idle),
            ("opening", State::Listening),
            ("heard", State::Thinking),
            ("plan_check", State::Asking),
            ("approval", State::Asking),
            ("dismissing", State::Idle),
        ] {
            assert_eq!(State::parse(phase), Some(state), "{phase}");
        }
        assert_eq!(State::parse("nonsense"), None);
        assert!(Status::from_json(&serde_json::json!({"level": 0.3})).is_none());
    }
}
