//! Running one planner segment, step by step, while the reply is still streaming.
//!
//! Each step that completes in the stream is validated like a whole program would be, then run at
//! once through the same runtime and policy as before: the runtime re-reads the screen for every
//! step, risky effects still go through the [`Approver`], and the user's Stop still ends the run.
//! The goal is asserted on a fresh read after the whole reply has arrived, as it always was.
//! A step that is still open when the reply ends (cut off by the token limit) never runs, and once
//! a step fails, nothing after it runs and the rest of the reply is not read.
use super::decider::Verdict;
use super::partial::StepStream;
use super::policy::{Approver, Guarded};
use super::{Options, Platform};
use crate::{Backend, DispatchError, Effect, MAX_PROGRAM_STEPS, Program, Session, Step, Ui};
use serde_json::Value;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

/// Why a streamed segment stopped early.
#[derive(Debug)]
pub enum Stop {
    /// A streamed step did not validate; the program as a whole is invalid.
    Invalid(String),
    /// A step failed at run time (the runtime's failure, as JSON).
    Failed(Value),
}

/// The streamed part of one segment.
pub struct Live {
    scan: StepStream,
    budget: usize,
    /// Steps that ran (and held), in order.
    pub ran: Vec<Step>,
    files: Vec<String>,
    pub stop: Option<Stop>,
    /// Labels of risky effects the user did not approve.
    pub refused: Vec<String>,
    /// Time spent running steps while the reply streamed.
    pub run_ms: u64,
    /// When the first effect of the run was delivered.
    pub first_effect: Option<Instant>,
    enabled: bool,
    /// An early "is it done?" asked after the previous segment; answered before any step runs.
    pub gate: Option<Receiver<Verdict>>,
    /// The early check confirmed the task is done, so nothing of this reply ran.
    pub early_done: bool,
    /// Time spent waiting for the early check.
    pub gate_ms: u64,
    /// What the early check said, once it was waited for.
    pub gate_verdict: Option<Verdict>,
    /// Texts the segment before this one typed (the keys were delivered) before it failed.
    /// Typing one of them again is stopped once: see [`Live::retyped`].
    pub no_retype: Vec<String>,
    /// Texts whose keys this segment delivered (or may have, when the acknowledgement was lost)
    /// with `type` steps, in order.
    pub typed: Vec<String>,
    /// A step was stopped because it typed such a text again.
    pub retype_blocked: bool,
    /// Effects that were delivered.
    pub delivered: u32,
    /// The reply's note was passed on as a `plan N:` line.
    note_said: bool,
    /// The number of this segment in the run (1-based), for the `plan N:` line.
    pub turn: u32,
}

impl Live {
    /// `enabled` false collects the text only; everything then runs after the reply.
    pub fn new(enabled: bool) -> Self {
        Self {
            scan: StepStream::new(),
            budget: MAX_PROGRAM_STEPS,
            ran: Vec::new(),
            files: Vec::new(),
            stop: None,
            refused: Vec::new(),
            run_ms: 0,
            first_effect: None,
            enabled,
            gate: None,
            early_done: false,
            gate_ms: 0,
            gate_verdict: None,
            no_retype: Vec::new(),
            retype_blocked: false,
            typed: Vec::new(),
            delivered: 0,
            note_said: false,
            turn: 0,
        }
    }

    /// The first of `steps` that types a text the failed segment before already delivered.
    ///
    /// Typed keys cannot be taken back, and a `type` step has no target the runtime could read
    /// back. When a segment types a line and then fails on its own goal (a guessed node name,
    /// say), planners tend to send the same segment again, and the line ends up in the
    /// document twice. So the repeat is refused once, with the reason; if the planner looks at
    /// the VIEW and still sends it, it runs.
    pub fn retyped(&mut self, steps: &[Step]) -> Option<String> {
        let text = steps.iter().find_map(|s| match s {
            Step::Type { text, .. } if self.no_retype.contains(text) => Some(text),
            _ => None,
        })?;
        self.retype_blocked = true;
        Some(typed_already(text))
    }

    /// Waits (up to 3 s) for the early check, once. True when it confirmed the task is done.
    pub fn gate_confirms(&mut self) -> bool {
        let Some(rx) = self.gate.take() else {
            return false;
        };
        let t = Instant::now();
        let v = rx
            .recv_timeout(Duration::from_secs(3))
            .unwrap_or(Verdict::Uncertain);
        self.gate_ms += t.elapsed().as_millis() as u64;
        self.gate_verdict = Some(v);
        self.early_done = v == Verdict::Confirmed;
        self.early_done
    }

    /// Takes the next piece of reply text and runs every step it completes.
    /// Returns false when reading the reply should stop.
    pub fn feed<P: Platform + ?Sized>(
        &mut self,
        chunk: &str,
        platform: &mut P,
        approver: &mut dyn Approver,
        opts: &Options,
        log: &mut dyn FnMut(&str),
    ) -> bool {
        let complete = self.scan.push(chunk);
        // The note is the first field of the reply: a viewer learns what the segment is for
        // about as soon as the first text arrives, long before the reply is complete.
        if !self.note_said
            && let Some(note) = partial_note(self.scan.text())
        {
            self.note_said = true;
            log(&format!("plan {}: {note}", self.turn));
        }
        if !self.enabled {
            return true;
        }
        for src in complete {
            if self.stop.is_some() || !self.refused.is_empty() || opts.cancelled() {
                return false;
            }
            let step = match Step::parse_one(&src, &mut self.budget) {
                Ok(s) => s,
                Err(e) => {
                    self.stop = Some(Stop::Invalid(format!("step {}: {e}", self.ran.len())));
                    return false;
                }
            };
            if self.gate_confirms() {
                return false;
            }
            if let Some(why) = self.retyped(std::slice::from_ref(&step)) {
                self.stop = Some(Stop::Invalid(format!("step {}: {why}", self.ran.len())));
                return false;
            }
            log(&format!("status: {}", status_of(&step)));
            let t = Instant::now();
            let result = self.run(
                platform,
                approver,
                opts,
                vec![step.clone()],
                self.ran.len(),
                false,
            );
            self.run_ms += t.elapsed().as_millis() as u64;
            match result {
                Ok(()) => self.ran.push(step),
                Err(f) => {
                    self.stop = Some(Stop::Failed(f));
                    return false;
                }
            }
        }
        self.stop.is_none() && self.refused.is_empty() && !opts.cancelled()
    }

    /// The whole reply text received.
    pub fn text(&self) -> &str {
        self.scan.text()
    }

    /// Runs `steps` (which start at `offset` in the program) as one part. `goal_last` marks the
    /// last step as the goal for failure paths.
    pub fn run<P: Platform + ?Sized>(
        &mut self,
        platform: &mut P,
        approver: &mut dyn Approver,
        opts: &Options,
        steps: Vec<Step>,
        offset: usize,
        goal_last: bool,
    ) -> Result<(), Value> {
        let part = Program::part(steps);
        let before = self.files.len();
        for f in part.files() {
            if !self.files.contains(&f) {
                self.files.push(f);
            }
        }
        if self.files.len() != before {
            platform.watch_files(self.files.clone());
        }
        // Inside the policy: what counts is when an effect was sent, not when the user was asked.
        let mut sent = Sent {
            inner: &mut *platform,
            first: &mut self.first_effect,
            delivered: &mut self.delivered,
        };
        let mut guarded = Guarded {
            inner: &mut sent,
            approver: &mut *approver,
            refused: Vec::new(),
            cancel: opts.cancel.as_deref(),
        };
        let mut again = None;
        let typing = Typing {
            inner: &mut guarded,
            typed: &mut self.typed,
            no_retype: &self.no_retype,
            again: &mut again,
        };
        let mut session = Session::part(&part, typing, offset, goal_last);
        let r = match session.run() {
            Ok(_) => Ok(()),
            Err(f) => Err(serde_json::to_value(f).unwrap_or_default()),
        };
        drop(session);
        self.refused.extend(guarded.refused);
        if let Some(text) = again {
            self.retype_blocked = true;
            return Err(serde_json::json!({ "reason": typed_already(&text) }));
        }
        r
    }
}

/// Why typing `text` is refused, once.
fn typed_already(text: &str) -> String {
    format!(
        "this types the same {} characters the last segment already typed, and those keys were delivered \
         or may have been: only something after the typing is known to have failed. Nothing was typed now. \
         Look at the VIEW: if the text is there, do not type it again and fix the goal; \
         if it is really missing, send the step again and it will run",
        text.chars().count()
    )
}

/// Notes when the first effect that was delivered was sent, and how many were.
struct Sent<'a, B: Backend + ?Sized> {
    inner: &'a mut B,
    first: &'a mut Option<Instant>,
    delivered: &'a mut u32,
}

impl<B: Backend + ?Sized> Backend for Sent<'_, B> {
    fn now(&self) -> u64 {
        self.inner.now()
    }
    fn refresh(&mut self) {
        self.inner.refresh()
    }
    fn snapshot(&self) -> &Ui {
        self.inner.snapshot()
    }
    fn advance(&mut self, until: u64) {
        self.inner.advance(until)
    }
    fn asking(&mut self, effect: &Effect) {
        self.inner.asking(effect)
    }
    fn dispatch(&mut self, effect: Effect) -> Result<(), DispatchError> {
        // An `open` now lasts until the app's window is up: the action is on screen from the
        // moment it is sent, so that moment is the "first action", not the return.
        let sent = Instant::now();
        let r = self.inner.dispatch(effect);
        if r.is_ok() {
            self.first.get_or_insert(sent);
            *self.delivered += 1;
        }
        r
    }
}

/// Notes which texts were typed, and stops one that the segment before already typed, wherever in
/// the program the step is (an `if` or `while` decides only now what it runs).
struct Typing<'a, B: Backend + ?Sized> {
    inner: &'a mut B,
    typed: &'a mut Vec<String>,
    no_retype: &'a [String],
    /// The text that was stopped.
    again: &'a mut Option<String>,
}

impl<B: Backend + ?Sized> Backend for Typing<'_, B> {
    fn now(&self) -> u64 {
        self.inner.now()
    }
    fn refresh(&mut self) {
        self.inner.refresh()
    }
    fn snapshot(&self) -> &Ui {
        self.inner.snapshot()
    }
    fn advance(&mut self, until: u64) {
        self.inner.advance(until)
    }
    fn asking(&mut self, effect: &Effect) {
        self.inner.asking(effect)
    }
    fn dispatch(&mut self, effect: Effect) -> Result<(), DispatchError> {
        let typed = match &effect {
            Effect::Type { text, .. } => Some(text.clone()),
            _ => None,
        };
        if let Some(text) = typed.as_ref().filter(|t| self.no_retype.contains(t)) {
            *self.again = Some(text.clone());
            return Err(DispatchError::Denied);
        }
        let r = self.inner.dispatch(effect);
        // A lost acknowledgement does not mean that nothing was typed.
        if matches!(r, Ok(()) | Err(DispatchError::Indeterminate)) {
            self.typed.extend(typed);
        }
        r
    }
}

/// What a step is doing, as a short phrase for a viewer ("Opening Files", "Waiting for Pictures").
/// These go out as `status:` progress lines the moment a step starts, so a pill has something
/// true to show during a wait instead of the title of a step that is long over.
pub fn status_of(step: &Step) -> String {
    use crate::Action;
    let named = |q: &crate::Query| q.name.clone().or_else(|| q.name_contains.clone());
    match step {
        Step::Open(t) if t.contains("://") || t.starts_with("tel:") || t.starts_with("smsto:") => {
            "Opening the link".into()
        }
        Step::Open(t) => format!("Opening {t}"),
        Step::Switch(t) => format!("Switching to {t}"),
        Step::Type { .. } => "Typing".into(),
        Step::Key { chord, .. } => format!("Pressing {chord}"),
        Step::Shell(_) => "Running a command".into(),
        Step::Call(n) => format!("Running {n}"),
        Step::Act { target, action, .. } => {
            let verb = match action {
                Action::Click => "Clicking",
                Action::LongClick => "Pressing and holding",
                Action::Focus => "Going to",
                Action::SetValue(_) => "Typing in",
            };
            match named(target) {
                Some(n) => format!("{verb} {n}"),
                None => verb.trim_end_matches(" in").to_string(),
            }
        }
        Step::WaitUntil { test, .. } => format!("Waiting for {}", awaited(test)),
        Step::Assert(_) | Step::If { .. } | Step::While { .. } => "Checking the screen".into(),
    }
}

/// What a wait is waiting for, in a few words.
fn awaited(test: &crate::Predicate) -> String {
    use crate::Predicate as P;
    match test {
        P::Exists(q) | P::Focus(q) => q
            .name
            .clone()
            .or_else(|| q.name_contains.clone())
            .or_else(|| q.role.clone())
            .unwrap_or_else(|| "the screen".into()),
        P::Window(w) => w.clone(),
        P::File(_) => "the file".into(),
        P::Output(_) => "the command".into(),
        P::Not(_) => "the screen to change".into(),
        P::All(ps) | P::Any(ps) => ps.first().map_or_else(|| "the screen".into(), awaited),
    }
}

/// The `note` of a reply that may be cut off after it, for the log and history.
pub fn partial_note(text: &str) -> Option<String> {
    let at = text.find("\"note\"")?;
    let rest = text[at + 6..].trim_start().strip_prefix(':')?;
    serde_json::Deserializer::from_str(rest)
        .into_iter::<String>()
        .next()?
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_note_of_a_cut_reply() {
        assert_eq!(
            partial_note(r#"{"note": "open \"Display\"", "program": {"steps": [{"op"#).as_deref(),
            Some("open \"Display\"")
        );
        assert_eq!(partial_note(r#"{"program":"#), None);
    }

    #[test]
    fn says_what_a_step_is_doing() {
        let step = |src: &str| Step::parse_one(src, &mut 10).unwrap();
        assert_eq!(status_of(&step(r#"{"open":"Files"}"#)), "Opening Files");
        assert_eq!(status_of(&step(r#"{"open":"tel:5551234"}"#)), "Opening the link");
        assert_eq!(
            status_of(&step(
                r#"{"wait_until":{"test":{"exists":{"name_contains":"pictures"}},"timeout_ms":3000}}"#
            )),
            "Waiting for pictures"
        );
        assert_eq!(
            status_of(&step(
                r#"{"wait_until":{"test":{"not":{"window":"foot"}},"timeout_ms":3000}}"#
            )),
            "Waiting for the screen to change"
        );
        assert_eq!(
            status_of(&step(
                r#"{"act":{"window":"w","target":{"role":"button","name":"Save"},"action":"click"}}"#
            )),
            "Clicking Save"
        );
        assert_eq!(
            status_of(&step(r#"{"key":{"window":"w","chord":"Ctrl+L"}}"#)),
            "Pressing Ctrl+L"
        );
    }

    #[test]
    fn a_repeat_of_typed_text_is_refused_once() {
        let step = |src: &str| Step::parse_one(src, &mut 10).unwrap();
        let typing = step(r#"{"type":{"window":"w","text":"Hello"}}"#);
        let mut live = Live::new(true);
        assert_eq!(live.retyped(std::slice::from_ref(&typing)), None);
        live.no_retype = vec!["Hello".into()];
        assert!(live.retyped(std::slice::from_ref(&typing)).is_some());
        assert!(live.retype_blocked);
        assert_eq!(
            live.retyped(&[step(r#"{"type":{"window":"w","text":"Other"}}"#)]),
            None
        );
    }
}
