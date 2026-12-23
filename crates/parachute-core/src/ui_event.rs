//! The UI event protocol: what the agent tells an on-screen surface (the pill
//! on Omarchy, the overlay on Android) and what the surface answers.
//!
//! Wire format: JSON lines. Each line is one [`UiEvent`] (agent to UI) or one
//! [`UiReply`] (UI to agent), tagged by `"type"`. On Linux the UI listens on
//! the Unix socket named by [`socket_path`]. Unknown types parse as
//! [`UiEvent::Unknown`], so old and new sides can talk to each other.
//!
//! ```text
//! {"type":"working","task":"Open the Files app and go to Documents."}
//! {"type":"step","index":1,"title":"open Files"}
//! {"type":"approval","id":7,"what":"click \"Empty Trash\"","timeout_ms":20000}
//! {"type":"approval_reply","id":7,"allow":false}
//! ```
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// What kind of action a mark shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ActionKind {
    #[default]
    Click,
    Type,
    Key,
    Focus,
    Other,
}

/// One event from the agent (or a control command) to the UI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UiEvent {
    /// The assistant was opened; nothing is heard yet.
    Open,
    /// The microphone is live.
    Listening,
    /// Microphone level, 0..1 (see `level_from_rms`). Sent about 30 times a second while listening.
    Level { level: f32 },
    /// The final transcript of a request.
    Heard { text: String },
    /// Ask the user to confirm a plan before acting. Answered by [`UiReply::PlanReply`].
    PlanCheck {
        id: u64,
        tldr: String,
        #[serde(default = "default_timeout")]
        timeout_ms: u32,
    },
    /// The agent started a task: it is in charge of the screen from here.
    Working { task: String },
    /// A new segment (a short program) with the model's note about it.
    Step { index: u32, title: String },
    /// One action on the screen. `rect` is `[x, y, w, h]` in global logical pixels, when known.
    Action {
        label: String,
        #[serde(default)]
        kind: ActionKind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rect: Option<[i32; 4]>,
    },
    /// What the agent is doing right now, as a short phrase ("Planning the next step",
    /// "Waiting for Pictures"). Sent when a model call, a step or a wait starts, so the surface
    /// can show it, and a running clock once it lasts over a second. Any later event replaces it.
    Doing { text: String },
    /// The done-checker is looking at the result.
    Checking,
    /// A risky action needs the user's yes. Answered by [`UiReply::ApprovalReply`]; a time-out is a no.
    Approval {
        id: u64,
        what: String,
        #[serde(default = "default_timeout")]
        timeout_ms: u32,
        /// It spends money: the surface says that it takes a click, and does not offer "say yes".
        #[serde(default)]
        payment: bool,
    },
    /// The open approval was answered by voice. The surface closes the question and answers it with
    /// [`UiReply::ApprovalReply`], unless something (Stop, a click, the time-out) came first.
    Answered {
        /// The [`UiEvent::Approval`] it answers; for any other question it does nothing.
        id: u64,
        allow: bool,
        /// False when nobody said no: there was no clear answer.
        #[serde(default)]
        said: bool,
    },
    /// The task ended.
    Done {
        ok: bool,
        /// The run's summary in the log's words; front ends use it only to tell how the run ended.
        summary: String,
        /// The words for the person ([`crate::agent::Outcome::user_text`]). Empty from a sender
        /// that has none: then `summary` is shown.
        #[serde(default)]
        text: String,
        #[serde(default)]
        ms: u64,
    },
    /// Something broke outside a task (no microphone, no model...).
    Error { message: String },
    /// The user's stop took effect.
    Stopped,
    /// Nothing is going on, but the assistant stays open.
    Idle,
    /// Close the surface.
    Dismiss,
    /// Control: stop the current work (`parachute stop`). `from_key` marks the Esc binding.
    StopRequest {
        #[serde(default)]
        from_key: bool,
    },
    /// The agent is about to press this chord itself, so its own Escape is not taken for the user's.
    AgentKey { chord: String },
    /// Control: is a UI there? Answered by [`UiReply::Status`].
    Ping,
    /// An event from a newer protocol version.
    #[serde(other)]
    Unknown,
}

fn default_timeout() -> u32 {
    20_000
}

/// Why an approval was not given. The person is told, and a time-out is not a no they said.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    /// They said or clicked no.
    Said,
    /// The time was up, the question was replaced, or the surface went away.
    #[default]
    NoAnswer,
    /// The step does not fit on the card, so nobody could know what they allowed.
    TooLong,
    /// Stop, Esc or close.
    Stopped,
}

/// One message from the UI back to the agent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UiReply {
    ApprovalReply {
        id: u64,
        allow: bool,
        /// Only when not allowed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        why: Option<Refusal>,
    },
    PlanReply {
        id: u64,
        ok: bool,
    },
    /// The user pressed Stop (or Esc): end the current work.
    Stop,
    /// The surface is closing; a persistent session should end.
    Dismissed,
    /// Answer to [`UiEvent::Ping`]: the phase shown, e.g. `"working"`.
    Status {
        phase: String,
    },
    #[serde(other)]
    Unknown,
}

impl UiEvent {
    /// One JSON line (without the newline).
    pub fn to_line(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{\"type\":\"unknown\"}".into())
    }

    /// Parse one line. Blank lines and broken JSON give `None`.
    pub fn parse(line: &str) -> Option<Self> {
        let line = line.trim();
        if line.is_empty() {
            return None;
        }
        serde_json::from_str(line).ok()
    }

    /// Turn one line of the agent loop's progress log into an event, if it means something
    /// to a viewer. The loop logs `segment N: note (...)`, `check (...)`, `model says done`.
    pub fn from_progress(line: &str) -> Option<Self> {
        let l = line.trim_end();
        if let Some(rest) = l.strip_prefix("segment ") {
            let (n, note) = rest.split_once(": ")?;
            let index = n.trim().parse().ok()?;
            // Drop the trailing "(1234 ms model...)".
            let title = match note.rfind(" (") {
                Some(i) if note.ends_with(')') && note[i..].contains(" ms model") => &note[..i],
                _ => note,
            };
            return Some(Self::Step {
                index,
                title: title.trim().to_string(),
            });
        }
        // `plan N: note` comes as soon as the note has streamed in; `segment N:` repeats it later.
        if let Some(rest) = l.strip_prefix("plan ") {
            let (n, note) = rest.split_once(": ")?;
            return Some(Self::Step {
                index: n.trim().parse().ok()?,
                title: note.trim().to_string(),
            });
        }
        if let Some(text) = l.strip_prefix("status: ") {
            return Some(match text.trim() {
                "Checking the result" => Self::Checking,
                t => Self::Doing { text: t.to_string() },
            });
        }
        if l.starts_with("model says done") || l.starts_with("check (") {
            return Some(Self::Checking);
        }
        if l == crate::agent::STOPPED {
            return Some(Self::Stopped);
        }
        None
    }
}

impl UiReply {
    pub fn to_line(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{\"type\":\"unknown\"}".into())
    }

    pub fn parse(line: &str) -> Option<Self> {
        let line = line.trim();
        if line.is_empty() {
            return None;
        }
        serde_json::from_str(line).ok()
    }
}

/// Where the UI listens: `$XDG_RUNTIME_DIR/parachute/ui.sock`, else `~/.local/state/parachute/ui.sock`.
/// `PARACHUTE_UI_SOCK` overrides both (tests).
pub fn socket_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("PARACHUTE_UI_SOCK").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(p));
    }
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir).join("parachute/ui.sock"));
    }
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join(".local/state/parachute/ui.sock"))
}

/// Map the RMS of 16-bit samples to a 0..1 level: -52 dB is 0, -16 dB is 1 (design tokens 4.7).
pub fn level_from_rms(rms: f32) -> f32 {
    let db = 20.0 * (rms / 32768.0 + 1e-7).log10();
    ((db + 52.0) / 36.0).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_round_trip_as_json_lines() {
        let all = [
            UiEvent::Open,
            UiEvent::Listening,
            UiEvent::Level { level: 0.5 },
            UiEvent::Heard {
                text: "open files".into(),
            },
            UiEvent::PlanCheck {
                id: 1,
                tldr: "I will open Files.".into(),
                timeout_ms: 9000,
            },
            UiEvent::Working { task: "t".into() },
            UiEvent::Step {
                index: 2,
                title: "open Files".into(),
            },
            UiEvent::Action {
                label: "click Documents".into(),
                kind: ActionKind::Click,
                rect: Some([1, 2, 3, 4]),
            },
            UiEvent::Doing {
                text: "Waiting for Pictures".into(),
            },
            UiEvent::Checking,
            UiEvent::Approval {
                id: 3,
                what: "click Send".into(),
                timeout_ms: 20_000,
                payment: false,
            },
            UiEvent::Done {
                ok: true,
                summary: "done".into(),
                text: String::new(),
                ms: 12,
            },
            UiEvent::Error {
                message: "no mic".into(),
            },
            UiEvent::Stopped,
            UiEvent::Idle,
            UiEvent::Dismiss,
            UiEvent::StopRequest { from_key: true },
            UiEvent::AgentKey {
                chord: "Escape".into(),
            },
            UiEvent::Ping,
        ];
        for e in all {
            let line = e.to_line();
            assert!(!line.contains('\n'));
            assert_eq!(UiEvent::parse(&line), Some(e), "{line}");
        }
    }

    #[test]
    fn unknown_types_and_missing_fields_are_tolerated() {
        assert_eq!(
            UiEvent::parse(r#"{"type":"hologram","x":1}"#),
            Some(UiEvent::Unknown)
        );
        assert_eq!(
            UiEvent::parse(r#"{"type":"approval","id":1,"what":"x"}"#),
            Some(UiEvent::Approval {
                id: 1,
                what: "x".into(),
                timeout_ms: 20_000,
                payment: false
            })
        );
        assert_eq!(
            UiEvent::parse(r#"{"type":"stop_request"}"#),
            Some(UiEvent::StopRequest { from_key: false })
        );
        assert_eq!(UiEvent::parse("not json"), None);
        assert_eq!(UiEvent::parse("  "), None);
        assert_eq!(UiReply::parse(r#"{"type":"later"}"#), Some(UiReply::Unknown));
    }

    #[test]
    fn replies_round_trip() {
        for r in [
            UiReply::ApprovalReply {
                id: 4,
                allow: true,
                why: None,
            },
            UiReply::PlanReply { id: 5, ok: false },
            UiReply::Stop,
            UiReply::Dismissed,
            UiReply::Status {
                phase: "working".into(),
            },
        ] {
            assert_eq!(UiReply::parse(&r.to_line()), Some(r));
        }
    }

    #[test]
    fn progress_lines_become_events() {
        assert_eq!(
            UiEvent::from_progress(
                "segment 2: open Files and go to Documents (1830 ms model, first text at 400 ms)"
            ),
            Some(UiEvent::Step {
                index: 2,
                title: "open Files and go to Documents".into()
            })
        );
        assert_eq!(
            UiEvent::from_progress("segment 1: click (the) button (12 ms model)"),
            Some(UiEvent::Step {
                index: 1,
                title: "click (the) button".into()
            })
        );
        assert_eq!(
            UiEvent::from_progress("model says done: yes (10 ms model)"),
            Some(UiEvent::Checking)
        );
        assert_eq!(
            UiEvent::from_progress("stopped by the user"),
            Some(UiEvent::Stopped)
        );
        assert_eq!(UiEvent::from_progress("  click \"Documents\" ok"), None);
    }

    #[test]
    fn level_maps_decibels() {
        assert_eq!(level_from_rms(0.0), 0.0);
        assert_eq!(level_from_rms(32768.0), 1.0);
        let mid = level_from_rms(32768.0 * 10f32.powf(-34.0 / 20.0));
        assert!((mid - 0.5).abs() < 0.01, "{mid}");
    }
}
