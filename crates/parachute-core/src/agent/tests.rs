//! The agent loop with a scripted, streaming model and the mock backend.
use super::decider::Offline;
use super::model::{Model, Msg, Reply};
use super::policy::{AllowAll, DenyRisky};
use super::*;
use crate::mock::Mock;
use crate::{Effect, Node, Ui};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// A window "w" with a Send button and a Next button.
struct Phone {
    mock: Mock,
    effects: Rc<Cell<usize>>,
}

impl Phone {
    fn new(effects: Rc<Cell<usize>>) -> Self {
        let ui = Ui {
            window: Some("w".into()),
            app: Some("w".into()),
            nodes: vec![Node::new(1, "button", "Send"), Node::new(2, "button", "Next")],
            ..Ui::default()
        };
        Self {
            mock: Mock::new(ui, Vec::new()),
            effects,
        }
    }
}

impl Backend for Phone {
    fn now(&self) -> u64 {
        self.mock.now()
    }
    fn refresh(&mut self) {}
    fn snapshot(&self) -> &Ui {
        self.mock.snapshot()
    }
    fn advance(&mut self, until: u64) {
        self.mock.advance(until)
    }
    fn dispatch(&mut self, effect: Effect) -> Result<(), crate::DispatchError> {
        let r = self.mock.dispatch(effect);
        if r.is_ok() {
            self.effects.set(self.effects.get() + 1);
        }
        r
    }
}

impl Platform for Phone {
    fn platform(&self) -> &'static str {
        "test"
    }
    fn other_windows(&mut self) -> String {
        String::new()
    }
    fn watch_files(&mut self, _: Vec<String>) {}
    fn drain_log(&mut self) -> Vec<String> {
        Vec::new()
    }
}

/// Streams its one reply in 4-character chunks and notes, after each chunk, how many effects
/// the phone had received. `cut` ends the reply early, as the token limit would.
struct Scripted {
    reply: String,
    cut: Option<usize>,
    effects: Rc<Cell<usize>>,
    seen: RefCell<Vec<usize>>,
}

impl Model for Scripted {
    fn name(&self) -> String {
        "scripted".into()
    }
    fn complete(&self, _: &str, _: &[Msg]) -> anyhow::Result<Reply> {
        unreachable!("the loop streams")
    }
    fn stream(&self, _: &str, _: &[Msg], on_text: &mut dyn FnMut(&str) -> bool) -> anyhow::Result<Reply> {
        let text: String = self.reply.chars().take(self.cut.unwrap_or(usize::MAX)).collect();
        let chars: Vec<char> = text.chars().collect();
        let mut sent = String::new();
        for chunk in chars.chunks(4) {
            let chunk: String = chunk.iter().collect();
            sent.push_str(&chunk);
            let go_on = on_text(&chunk);
            self.seen.borrow_mut().push(self.effects.get());
            if !go_on {
                break;
            }
        }
        Ok(Reply {
            text: sent,
            truncated: self.cut.is_some(),
            ..Reply::default()
        })
    }
}

fn reply(steps: &str) -> String {
    format!(
        r#"{{"note":"n","program":{{"version":1,"steps":[{steps}],"goal":{{"exists":{{"role":"button","name":"Next"}}}}}},"finishes_task":true}}"#
    )
}

const KEY: &str = r#"{"key":{"window":"w","chord":"Tab"}}"#;

fn run(reply: String, cut: Option<usize>, stream: bool, risky_ok: bool) -> (Outcome, Vec<usize>, usize) {
    let effects = Rc::new(Cell::new(0));
    let mut phone = Phone::new(effects.clone());
    let model = Scripted {
        reply,
        cut,
        effects: effects.clone(),
        seen: RefCell::new(Vec::new()),
    };
    let opts = Options {
        max_turns: 1,
        stream,
        ..Options::default()
    };
    let (mut allow, mut deny) = (AllowAll, DenyRisky);
    let approver: &mut dyn Approver = if risky_ok { &mut allow } else { &mut deny };
    let out = run_task(
        &mut phone,
        &model,
        &mut Offline,
        approver,
        "t",
        &opts,
        &mut |_| (),
    );
    let seen = model.seen.into_inner();
    (out, seen, effects.get())
}

#[test]
fn steps_run_while_the_reply_is_still_streaming() {
    let (out, seen, effects) = run(reply(&format!("{KEY},{KEY}")), None, true, true);
    assert!(out.ok, "{}", out.summary);
    assert_eq!(effects, 2);
    // The first effect was delivered while chunks were still to come.
    let first = seen.iter().position(|&n| n > 0).expect("an effect ran");
    assert!(
        first < seen.len() - 5,
        "first effect after chunk {first} of {}",
        seen.len()
    );
    assert!(out.timing.first_action_ms <= out.ms);
}

#[test]
fn without_streaming_nothing_runs_before_the_reply_ends() {
    let (out, seen, effects) = run(reply(&format!("{KEY},{KEY}")), None, false, true);
    assert!(out.ok, "{}", out.summary);
    assert_eq!(effects, 2);
    assert!(seen.iter().all(|&n| n == 0));
}

#[test]
fn a_step_cut_off_by_the_token_limit_never_runs() {
    let text = reply(&format!("{KEY},{KEY}"));
    // Cut inside the second step.
    let cut = text.find(KEY).unwrap() + KEY.len() + 10;
    let (out, _, effects) = run(text, Some(cut), true, true);
    assert!(!out.ok);
    assert_eq!(effects, 1, "only the complete first step ran");
}

#[test]
fn a_failed_step_stops_the_segment_and_the_reading() {
    let missing = r#"{"act":{"window":"w","target":{"role":"button","name":"Nope"},"action":"click"}}"#;
    let text = reply(&format!("{missing},{KEY},{KEY}"));
    let (out, seen, effects) = run(text.clone(), None, true, true);
    assert!(!out.ok);
    assert_eq!(effects, 0, "nothing after the failed step ran");
    assert!(
        seen.len() < text.chars().count().div_ceil(4),
        "the rest of the reply was not read"
    );
    assert!(
        out.turns[0].result.contains("/steps/0"),
        "{}",
        out.turns[0].result
    );
}

#[test]
fn a_streamed_risky_click_still_needs_approval() {
    let send = r#"{"act":{"window":"w","target":{"role":"button","name":"Send"},"action":"click"}}"#;
    let (out, _, effects) = run(reply(&format!("{send},{KEY}")), None, true, false);
    assert!(!out.ok);
    assert!(out.summary.contains("did not approve"), "{}", out.summary);
    assert_eq!(effects, 0);
}

#[test]
fn an_invalid_streamed_step_is_reported_and_nothing_after_runs() {
    let bad = r#"{"key":{"window":"w","chord":"Tab","extra":1}}"#;
    let (out, _, effects) = run(reply(&format!("{KEY},{bad},{KEY}")), None, true, true);
    assert!(!out.ok);
    assert_eq!(effects, 1);
}
