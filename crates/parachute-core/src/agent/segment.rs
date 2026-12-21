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
        }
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
    ) -> bool {
        let complete = self.scan.push(chunk);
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
        let mut guarded = Guarded {
            inner: &mut *platform,
            approver: &mut *approver,
            refused: Vec::new(),
            cancel: opts.cancel.as_deref(),
        };
        let timed = Timed {
            inner: &mut guarded,
            first: &mut self.first_effect,
        };
        let mut session = Session::part(&part, timed, offset, goal_last);
        let r = match session.run() {
            Ok(_) => Ok(()),
            Err(f) => Err(serde_json::to_value(f).unwrap_or_default()),
        };
        drop(session);
        self.refused.extend(guarded.refused);
        r
    }
}

/// Notes when the first effect is delivered.
struct Timed<'a, B: Backend + ?Sized> {
    inner: &'a mut B,
    first: &'a mut Option<Instant>,
}

impl<B: Backend + ?Sized> Backend for Timed<'_, B> {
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
    fn dispatch(&mut self, effect: Effect) -> Result<(), DispatchError> {
        let r = self.inner.dispatch(effect);
        if r.is_ok() {
            self.first.get_or_insert_with(Instant::now);
        }
        r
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
}
