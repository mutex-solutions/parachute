//! What Parachute is doing right now, for the bar item.
//!
//! Two sources, in this order:
//!
//! 1. The UI event socket of the running assistant, `$XDG_RUNTIME_DIR/parachute/ui.sock`:
//!    JSON lines; every object with a `"state"` field is a state change
//!    (`{"state":"working","detail":"Opening Chromium"}`).
//! 2. The state file `$XDG_RUNTIME_DIR/parachute/state.json`, one JSON object:
//!    `{"state":"listening","detail":"","pid":1234,"at":1798000000}`. Anything may write it
//!    (`parachute state set working "Opening Chromium"`). A file whose `pid` is gone, or
//!    that says `done` for longer than a few seconds, reads as idle.

use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The states the bar item can show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum State {
    Idle,
    Listening,
    Thinking,
    Working,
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
            State::Done => "done",
            State::Error => "error",
        }
    }

    /// Parse a state word. Words other helpers use for the same thing are accepted.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "idle" | "hidden" | "closed" | "ready" => State::Idle,
            "listening" | "hearing" | "recording" => State::Listening,
            "thinking" | "transcribing" | "planning" | "understanding" => State::Thinking,
            "working" | "acting" | "running" | "approval" | "asking" | "speaking" => State::Working,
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
}

impl Status {
    pub fn idle() -> Self {
        Self {
            state: State::Idle,
            detail: String::new(),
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
        Some(Self { state, detail })
    }
}

/// `$XDG_RUNTIME_DIR/parachute`, or `~/.local/state/parachute` without a runtime directory.
pub fn runtime_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(dir).join("parachute");
    }
    let home = std::env::var_os("HOME").unwrap_or_default();
    PathBuf::from(home).join(".local/state/parachute")
}

/// The UI event socket of the running assistant.
pub fn ui_sock() -> PathBuf {
    runtime_dir().join("ui.sock")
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

/// Write the state file (atomically). `pid` is the process whose life the state is tied to.
pub fn write(status: &Status, pid: Option<u32>) -> std::io::Result<()> {
    let dir = runtime_dir();
    std::fs::create_dir_all(&dir)?;
    let body = serde_json::json!({
        "state": status.state.name(),
        "detail": status.detail,
        "pid": pid,
        "at": now(),
    });
    let tmp = dir.join(format!("state.json.{}", std::process::id()));
    std::fs::write(&tmp, body.to_string())?;
    std::fs::rename(tmp, state_file())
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

/// Call `on_change` with the current status, then again every time it changes. Never
/// returns unless `on_change` returns false (the reader went away).
pub fn follow(mut on_change: impl FnMut(&Status) -> bool) {
    let mut last: Option<Status> = None;
    let mut emit = |s: Status, last: &mut Option<Status>| -> bool {
        if last.as_ref() == Some(&s) {
            return true;
        }
        let keep = on_change(&s);
        *last = Some(s);
        keep
    };
    loop {
        // While an assistant serves the socket, it is the truth.
        if let Ok(stream) = UnixStream::connect(ui_sock()) {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            let mut done_at: Option<std::time::Instant> = None;
            loop {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) => break,
                    Ok(_) => {
                        let status = serde_json::from_str::<Value>(&line)
                            .ok()
                            .and_then(|v| Status::from_json(&v));
                        if let Some(s) = status {
                            done_at =
                                matches!(s.state, State::Done | State::Error).then(std::time::Instant::now);
                            if !emit(s, &mut last) {
                                return;
                            }
                        }
                    }
                    Err(e)
                        if matches!(
                            e.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                        ) =>
                    {
                        // Quiet socket: let a finished state fade back to idle.
                        if done_at.is_some_and(|t| t.elapsed().as_secs() >= LINGER_S) {
                            done_at = None;
                            if !emit(Status::idle(), &mut last) {
                                return;
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
        }
        if !emit(read_file(), &mut last) {
            return;
        }
        std::thread::sleep(Duration::from_millis(250));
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
        assert_eq!(State::parse("nonsense"), None);
        assert!(Status::from_json(&serde_json::json!({"level": 0.3})).is_none());
    }
}
