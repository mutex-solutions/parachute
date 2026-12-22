//! The agent loop with a scripted, streaming model and the mock backend.
use super::decider::{self, Decider, Offline, Verdict};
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
    /// Replies for later calls, in order (the last one repeats).
    later: RefCell<Vec<String>>,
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
        let next = {
            let mut later = self.later.borrow_mut();
            if later.is_empty() {
                None
            } else {
                Some(later.remove(0))
            }
        };
        let text: String = next
            .as_ref()
            .unwrap_or(&self.reply)
            .chars()
            .take(self.cut.unwrap_or(usize::MAX))
            .collect();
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
        later: RefCell::new(Vec::new()),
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

/// Answers every early check with one verdict and counts the calls; the final check is uncertain.
struct EarlyJev(Verdict, Rc<Cell<usize>>);

impl Decider for EarlyJev {
    fn name(&self) -> &'static str {
        "early-test"
    }
    fn is_done(&mut self, _: &str, _: &str) -> anyhow::Result<decider::Decision> {
        Ok(decider::Decision {
            verdict: Verdict::Uncertain,
            why: String::new(),
            ms: 0,
            tokens: 0,
        })
    }
    fn early(&self, _: &str, _: &str) -> Option<std::sync::mpsc::Receiver<Verdict>> {
        self.1.set(self.1.get() + 1);
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(self.0).ok()?;
        Some(rx)
    }
}

/// Turn 1 runs one key press and does not claim to finish; turn 2 would press twice more.
fn two_turns(early: Verdict) -> (Outcome, usize, usize) {
    let effects = Rc::new(Cell::new(0));
    let asked = Rc::new(Cell::new(0));
    let mut phone = Phone::new(effects.clone());
    let first = reply(KEY).replace("\"finishes_task\":true", "\"finishes_task\":false");
    let model = Scripted {
        reply: reply(&format!("{KEY},{KEY}")),
        later: RefCell::new(vec![first]),
        cut: None,
        effects: effects.clone(),
        seen: RefCell::new(Vec::new()),
    };
    let opts = Options {
        max_turns: 2,
        ..Options::default()
    };
    let mut jev = EarlyJev(early, asked.clone());
    let out = run_task(
        &mut phone,
        &model,
        &mut jev,
        &mut AllowAll,
        "t",
        &opts,
        &mut |_| (),
    );
    (out, effects.get(), asked.get())
}

#[test]
fn a_confident_early_check_ends_the_run_before_the_next_reply_acts() {
    let (out, effects, asked) = two_turns(Verdict::Confirmed);
    assert!(out.ok, "{}", out.summary);
    assert_eq!(asked, 1);
    assert_eq!(effects, 1, "nothing of the second reply ran");
}

#[test]
fn an_unsure_early_check_changes_nothing() {
    let (out, effects, asked) = two_turns(Verdict::Uncertain);
    assert_eq!(asked, 1);
    assert_eq!(effects, 3, "the second reply ran in full");
    assert!(!out.ok, "the final check was unsure, so the run is not done");
}

#[test]
fn an_early_check_keeps_the_answer_of_a_done_reply() {
    let effects = Rc::new(Cell::new(0));
    let asked = Rc::new(Cell::new(0));
    let mut phone = Phone::new(effects.clone());
    let first = reply(KEY).replace("\"finishes_task\":true", "\"finishes_task\":false");
    let model = Scripted {
        reply: r#"{"done":"There are 35 files."}"#.into(),
        later: RefCell::new(vec![first]),
        cut: None,
        effects: effects.clone(),
        seen: RefCell::new(Vec::new()),
    };
    let opts = Options {
        max_turns: 2,
        ..Options::default()
    };
    let mut jev = EarlyJev(Verdict::Confirmed, asked.clone());
    let out = run_task(
        &mut phone,
        &model,
        &mut jev,
        &mut AllowAll,
        "t",
        &opts,
        &mut |_| (),
    );
    assert!(out.ok);
    assert_eq!(out.summary, "There are 35 files.");
}

#[test]
fn the_outcome_says_why_the_run_ended() {
    let end = |reply: String, risky_ok: bool| run(reply, None, true, risky_ok).0.end;
    assert_eq!(end(reply(KEY), true), End::Done);
    let send = r#"{"act":{"window":"w","target":{"role":"button","name":"Send"},"action":"click"}}"#;
    assert_eq!(end(reply(send), false), End::Refused);
    assert_eq!(end(r#"{"fail":"needs your password"}"#.into(), true), End::GaveUp);
    // The offline checker never confirms, so a bare "done" stays unverified and is not ok.
    let (out, _, _) = run(r#"{"done":"all set"}"#.into(), None, true, true);
    assert_eq!((out.end, out.ok), (End::Unverified, false));
    let missing = r#"{"act":{"window":"w","target":{"role":"button","name":"Nope"},"action":"click"}}"#;
    assert_eq!(
        end(reply(missing), true),
        End::OutOfTurns,
        "one turn, and it failed"
    );

    let effects = Rc::new(Cell::new(0));
    let model = Scripted {
        reply: reply(KEY),
        later: RefCell::new(Vec::new()),
        cut: None,
        effects: effects.clone(),
        seen: RefCell::new(Vec::new()),
    };
    let opts = Options {
        cancel: Some(Arc::new(AtomicBool::new(true))),
        ..Options::default()
    };
    let out = run_task(
        &mut Phone::new(effects.clone()),
        &model,
        &mut Offline,
        &mut AllowAll,
        "t",
        &opts,
        &mut |_| (),
    );
    assert_eq!((out.end, effects.get()), (End::Stopped, 0));
    assert_eq!(
        serde_json::to_value(&out).unwrap()["end"],
        "stopped",
        "front ends read it as snake_case"
    );
}

#[test]
fn verbose_runs_log_the_planner_reply() {
    let effects = Rc::new(Cell::new(0));
    let model = Scripted {
        reply: reply(KEY),
        later: RefCell::new(Vec::new()),
        cut: None,
        effects: effects.clone(),
        seen: RefCell::new(Vec::new()),
    };
    let opts = Options {
        max_turns: 1,
        verbose: true,
        ..Options::default()
    };
    let mut lines = Vec::new();
    run_task(
        &mut Phone::new(effects),
        &model,
        &mut Offline,
        &mut AllowAll,
        "t",
        &opts,
        &mut |l| lines.push(l.to_string()),
    );
    let logged = lines.iter().find(|l| l.starts_with("--- turn 1 reply ---"));
    assert!(logged.is_some_and(|l| l.contains(KEY)), "{lines:?}");
}

#[test]
fn only_a_goal_that_needs_a_file_skips_the_checker() {
    let needs = |goal: &str| !required_files(&crate::Predicate::parse(goal).unwrap()).is_empty();
    assert!(needs(r#"{"file":"~/notes.txt"}"#));
    assert!(needs(r#"{"all":[{"window":"w"},{"file":"~/notes.txt"}]}"#));
    assert!(!needs(r#"{"exists":{"role":"button","name":"file"}}"#));
    assert!(!needs(r#"{"any":[{"file":"~/notes.txt"},{"window":"w"}]}"#));
    assert!(!needs(r#"{"not":{"file":"~/notes.txt"}}"#));
}

#[test]
fn a_plan_that_goes_in_circles_ends_the_run_early() {
    let effects = Rc::new(Cell::new(0));
    let model = Scripted {
        reply: reply(KEY).replace(r#""finishes_task":true"#, r#""finishes_task":false"#),
        later: RefCell::new(Vec::new()),
        cut: None,
        effects: effects.clone(),
        seen: RefCell::new(Vec::new()),
    };
    let out = run_task(
        &mut Phone::new(effects.clone()),
        &model,
        &mut Offline,
        &mut AllowAll,
        "t",
        &Options::default(),
        &mut |_| (),
    );
    // One first run, then three repeats on a screen that never changed: not all 12 turns.
    assert_eq!((out.end, out.model_calls), (End::Failed, 4), "{}", out.summary);
    assert!(out.summary.contains("no progress"), "{}", out.summary);
}

#[test]
fn what_the_person_hears_is_a_plain_sentence() {
    let send = r#"{"act":{"window":"w","target":{"role":"button","name":"Send"},"action":"click"}}"#;
    let (out, _, _) = run(reply(send), None, true, false);
    assert_eq!(out.user_text(), "I stopped before a step that needs your OK.");
    let mut out = run(r#"{"done":"all set"}"#.into(), None, true, true).0;
    assert!(
        out.user_text().starts_with("I think this is done"),
        "{}",
        out.user_text()
    );
    out.end = End::ModelError;
    out.summary = "model error: model call failed: HTTP 401: {..}".into();
    assert_eq!(
        out.user_text(),
        "The model refused my key. Check the model settings."
    );
    // A confirmed segment: the planner's step note is not read to the person.
    let (out, _, _) = run(reply(KEY), None, true, true);
    assert_eq!(out.end, End::Done);
    assert_eq!(out.user_text(), "Done.");
}

/// A desktop where "Calculator" is an installed app that is not open yet.
struct Desk(Phone);

impl Backend for Desk {
    fn now(&self) -> u64 {
        self.0.now()
    }
    fn refresh(&mut self) {}
    fn snapshot(&self) -> &Ui {
        self.0.snapshot()
    }
    fn advance(&mut self, until: u64) {
        self.0.advance(until)
    }
    fn dispatch(&mut self, effect: Effect) -> Result<(), crate::DispatchError> {
        self.0.dispatch(effect)
    }
}

impl Platform for Desk {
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
    fn can_open(&mut self, name: &str) -> bool {
        name.eq_ignore_ascii_case("calculator")
    }
}

/// Confirms every final check.
struct Yes;

impl Decider for Yes {
    fn name(&self) -> &'static str {
        "yes"
    }
    fn is_done(&mut self, _: &str, _: &str) -> anyhow::Result<decider::Decision> {
        Ok(decider::Decision {
            verdict: Verdict::Confirmed,
            why: String::new(),
            ms: 0,
            tokens: 0,
        })
    }
}

fn fast_open(task: &str, fast: bool) -> (Outcome, usize, Vec<String>) {
    let effects = Rc::new(Cell::new(0));
    let mut desk = Desk(Phone::new(effects.clone()));
    let model = Scripted {
        reply: r#"{"done":"It is open."}"#.into(),
        later: RefCell::new(Vec::new()),
        cut: None,
        effects: effects.clone(),
        seen: RefCell::new(Vec::new()),
    };
    let opts = Options {
        fast_open: fast,
        ..Options::default()
    };
    let mut lines = Vec::new();
    let out = run_task(
        &mut desk,
        &model,
        &mut Yes,
        &mut AllowAll,
        task,
        &opts,
        &mut |l| lines.push(l.to_string()),
    );
    (out, effects.get(), lines)
}

#[test]
fn a_task_that_only_opens_an_app_needs_no_planner_call() {
    let (out, effects, lines) = fast_open("Open the calculator.", true);
    assert_eq!((out.end, out.model_calls, effects), (End::Done, 0, 1));
    assert_eq!(out.turns[0].note, "Open calculator");
    // The pill hears about it at once.
    assert!(
        lines.iter().any(|l| l == "status: Opening calculator"),
        "{lines:?}"
    );
    // Switched off, or an app the platform does not know: the planner decides, as before.
    let (out, effects, _) = fast_open("Open the calculator.", false);
    assert_eq!((out.model_calls, effects), (1, 0));
    let (out, effects, _) = fast_open("Open the door.", true);
    assert_eq!((out.model_calls, effects), (1, 0));
}

#[test]
fn an_app_opened_ahead_is_in_the_history_of_the_first_planner_call() {
    let (out, effects, lines) = fast_open("Open the calculator and add 2 and 2.", true);
    // The app was opened by the runtime, then the planner was asked (and said done).
    assert_eq!((out.end, out.model_calls, effects), (End::Done, 1, 1));
    assert!(
        lines
            .iter()
            .any(|l| l == "status: Thinking" || l == "status: Planning the next step")
    );
}

#[test]
fn a_done_that_reads_like_a_step_is_not_kept_but_an_answer_is() {
    // The planner sometimes answers `done` with its next order: nobody is told to do it.
    let (out, _, _) = run(
        r#"{"done":"Open Display settings and enable dark theme if it is off."}"#.into(),
        None,
        true,
        true,
    );
    assert_eq!(out.summary, "");
    assert_eq!(out.end, End::Unverified);
    assert_eq!(
        out.user_text(),
        "I think this is done, but I could not confirm it."
    );
    // The answer to a question is the whole point of the run.
    let (out, _, _) = run(
        r#"{"done":"Today is Tuesday, 22 December 2026."}"#.into(),
        None,
        true,
        true,
    );
    assert_eq!(out.summary, "Today is Tuesday, 22 December 2026.");
    assert!(
        out.spoken_text().ends_with("Today is Tuesday, 22 December 2026."),
        "{}",
        out.spoken_text()
    );
}

#[test]
fn text_typed_by_a_failed_segment_is_not_typed_again_unasked() {
    // Every turn types "Hello" and then asserts something that is not on screen.
    let typing = r#"{"note":"type","program":{"version":1,"steps":[{"type":{"window":"w","text":"Hello"}}],"goal":{"exists":{"name":"Nowhere"}}},"finishes_task":true}"#;
    let effects = Rc::new(Cell::new(0));
    let mut phone = Phone::new(effects.clone());
    let model = Scripted {
        reply: typing.into(),
        later: RefCell::new(Vec::new()),
        cut: None,
        effects: effects.clone(),
        seen: RefCell::new(Vec::new()),
    };
    let opts = Options {
        max_turns: 2,
        ..Options::default()
    };
    let mut lines = Vec::new();
    let out = run_task(
        &mut phone,
        &model,
        &mut Offline,
        &mut AllowAll,
        "t",
        &opts,
        &mut |l| lines.push(l.to_string()),
    );
    // Turn 1 typed and failed on its goal; turn 2's identical typing was refused, not run.
    assert_eq!(effects.get(), 1, "{lines:?}");
    assert_eq!(out.end, End::OutOfTurns);
    assert!(lines.iter().any(|l| l.contains("already typed")), "{lines:?}");
    // Asked a third time, it runs: the planner has been told and insists.
    let effects = Rc::new(Cell::new(0));
    let mut phone = Phone::new(effects.clone());
    let model = Scripted {
        reply: typing.into(),
        later: RefCell::new(Vec::new()),
        cut: None,
        effects: effects.clone(),
        seen: RefCell::new(Vec::new()),
    };
    let opts = Options {
        max_turns: 3,
        ..Options::default()
    };
    run_task(
        &mut phone,
        &model,
        &mut Offline,
        &mut AllowAll,
        "t",
        &opts,
        &mut |_| (),
    );
    assert_eq!(effects.get(), 2);
}

#[test]
fn the_planner_is_told_what_a_done_sentence_is_for() {
    assert!(prompt::SYSTEM.contains("read aloud to the user"));
    assert!(prompt::SYSTEM.contains("Never an instruction or a plan"));
    assert!(prompt::SYSTEM.contains("If the TASK is a question"));
}

#[test]
fn a_file_goal_counts_only_for_a_file_this_run_changed() {
    /// The mock with one file on disk, changed at `at`.
    struct Disk(Phone, SystemTime);
    impl Backend for Disk {
        fn now(&self) -> u64 {
            self.0.now()
        }
        fn snapshot(&self) -> &Ui {
            self.0.snapshot()
        }
        fn advance(&mut self, until: u64) {
            self.0.advance(until)
        }
        fn dispatch(&mut self, effect: Effect) -> Result<(), crate::DispatchError> {
            self.0.dispatch(effect)
        }
    }
    impl Platform for Disk {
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
        fn changed_since(&mut self, path: &str, since: SystemTime) -> bool {
            assert_eq!(path, "~/n.txt");
            self.1 >= since
        }
    }
    let typing = |text: &str| {
        format!(
            r#"{{"program":{{"version":1,"steps":[{{"type":{{"window":"w","text":"{text}"}}}}],"goal":{{"file":"~/n.txt"}}}},"finishes_task":true}}"#
        )
    };
    let hour = Duration::from_secs(3600);
    // The word "shell" in typed text is not a shell step, which would need the checker.
    for (at, text, ok) in [
        (SystemTime::now() + hour, "shell", true),
        (SystemTime::now() - hour, "shell", false),
    ] {
        let effects = Rc::new(Cell::new(0));
        let mut phone = Phone::new(effects.clone());
        phone.mock = Mock::new(
            Ui {
                files: ["~/n.txt".to_string()].into(),
                ..phone.mock.snapshot().clone()
            },
            Vec::new(),
        );
        let model = Scripted {
            reply: typing(text),
            later: RefCell::default(),
            cut: None,
            effects,
            seen: RefCell::default(),
        };
        let opts = Options {
            max_turns: 1,
            ..Options::default()
        };
        // This checker is never sure, so only the file can end the run well.
        let mut unsure = EarlyJev(Verdict::Uncertain, Rc::default());
        let out = run_task(
            &mut Disk(phone, at),
            &model,
            &mut unsure,
            &mut AllowAll,
            "t",
            &opts,
            &mut |_| (),
        );
        assert_eq!(out.ok, ok, "{}", out.summary);
    }
}

/// Keeps what it was asked and confirms.
struct Asked(Vec<String>);

impl Decider for Asked {
    fn name(&self) -> &'static str {
        "asked"
    }
    fn is_done(&mut self, task: &str, _: &str) -> anyhow::Result<decider::Decision> {
        self.0.push(task.to_string());
        Ok(decider::Decision {
            verdict: Verdict::Confirmed,
            why: String::new(),
            ms: 0,
            tokens: 0,
        })
    }
}

#[test]
fn the_checker_is_given_the_answer_to_a_question() {
    let effects = Rc::new(Cell::new(0));
    let mut phone = Phone::new(effects.clone());
    let model = Scripted {
        reply: r#"{"done":"Canberra is the capital of Australia."}"#.into(),
        later: RefCell::new(Vec::new()),
        cut: None,
        effects,
        seen: RefCell::new(Vec::new()),
    };
    let mut checker = Asked(Vec::new());
    let task = "What is the capital of Australia?";
    let out = run_task(
        &mut phone,
        &model,
        &mut checker,
        &mut AllowAll,
        task,
        &Options::default(),
        &mut |_| {},
    );
    assert!(out.ok);
    assert_eq!(checker.0.len(), 1);
    assert!(checker.0[0].starts_with(task));
    assert!(
        checker.0[0].contains("Canberra is the capital"),
        "{}",
        checker.0[0]
    );
}

/// A platform that still holds a log line of the task before.
struct Leftover(Phone, Vec<String>);

impl Backend for Leftover {
    fn now(&self) -> u64 {
        self.0.now()
    }
    fn refresh(&mut self) {}
    fn snapshot(&self) -> &Ui {
        self.0.snapshot()
    }
    fn advance(&mut self, until: u64) {
        self.0.advance(until)
    }
    fn dispatch(&mut self, effect: Effect) -> Result<(), crate::DispatchError> {
        self.0.dispatch(effect)
    }
}

impl Platform for Leftover {
    fn platform(&self) -> &'static str {
        "test"
    }
    fn other_windows(&mut self) -> String {
        String::new()
    }
    fn watch_files(&mut self, _: Vec<String>) {}
    fn drain_log(&mut self) -> Vec<String> {
        std::mem::take(&mut self.1)
    }
}

#[test]
fn a_shell_step_is_found_at_any_depth() {
    let steps = |src: &str| {
        let src = format!(r#"{{"version":1,"steps":[{src}],"goal":{{"window":"w"}}}}"#);
        runs_shell(Program::parse(&src).unwrap().steps())
    };
    assert!(steps(
        r#"{"if":{"test":{"window":"w"},"then":[],"else":[{"shell":"ls"}]}}"#
    ));
    assert!(!steps(r#"{"type":{"window":"w","text":"shell"}}"#));
}

#[test]
fn knows_a_question_from_a_request() {
    for q in [
        "What is the date?",
        "How many files are in Downloads",
        "Battery level?",
        "Tell me the time",
    ] {
        assert!(is_question(q), "{q}");
    }
    for r in [
        "Can you open Settings?",
        "Do the dishes list",
        "Tell Sam I am late",
        "Open Settings",
    ] {
        assert!(!is_question(r), "{r}");
    }
}

#[test]
fn actions_of_a_stopped_task_are_not_reported_in_the_next_one() {
    let effects = Rc::new(Cell::new(0));
    let mut desk = Leftover(
        Phone::new(effects.clone()),
        vec!["open LibreOffice Writer ok".into()],
    );
    let model = Scripted {
        reply: reply(KEY),
        later: RefCell::new(Vec::new()),
        cut: None,
        effects,
        seen: RefCell::new(Vec::new()),
    };
    let mut lines = Vec::new();
    let out = run_task(
        &mut desk,
        &model,
        &mut Offline,
        &mut AllowAll,
        "press Tab",
        &Options::default(),
        &mut |l| lines.push(l.to_string()),
    );
    assert!(out.ok);
    assert!(out.turns.iter().all(|t| t.actions.is_empty()), "{:?}", out.turns);
    assert!(!lines.iter().any(|l| l.contains("Writer")), "{lines:?}");
}
