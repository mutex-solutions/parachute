//! Regression tests for the bug hunt on the agent loop: one test per finding, through the public
//! API, with a scripted model, a scripted checker and the mock backend.
use parachute_core::agent::decider::{Decider, Decision, ModelDecider, Offline, Verdict};
use parachute_core::agent::model::{HttpModel, Model, Msg, Reply, extract_json};
use parachute_core::agent::plan::{
    PlanApprover, PlanCheck, PlanDecision, PlanReport, PlanRequest, interpret, run_task_checked, wants_plan,
};
use parachute_core::agent::policy::{AllowAll, Approver};
use parachute_core::agent::{End, Mode, Options, Outcome, Platform, run_task};
use parachute_core::mock::{Change, Event, Mock};
use parachute_core::ui_event::UiEvent;
use parachute_core::{
    Backend, DispatchError, Effect, MAX_PROGRAM_STEPS, Node, Predicate, Program, Reason, Session, Step,
    Truth, Ui, view,
};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

type Effects = Rc<RefCell<Vec<Effect>>>;

/// The mock as a platform that writes the log lines the real ones write.
struct Desk {
    mock: Mock,
    sent: Effects,
    log: Vec<String>,
    apps: Vec<&'static str>,
    /// Every dispatch fails with this.
    fails: Option<DispatchError>,
    /// Time a dispatch takes.
    slow: Duration,
    /// Added to the screen by the second effect.
    second: Option<Node>,
    /// What every read after the first one shows.
    settled: Option<Ui>,
    reads: usize,
}

impl Desk {
    fn new(ui: Ui) -> Self {
        Self::with(Mock::new(ui, Vec::new()))
    }
    fn with(mock: Mock) -> Self {
        Self {
            mock,
            sent: Effects::default(),
            log: Vec::new(),
            apps: Vec::new(),
            fails: None,
            slow: Duration::ZERO,
            second: None,
            settled: None,
            reads: 0,
        }
    }
}

impl Backend for Desk {
    fn now(&self) -> u64 {
        self.mock.now()
    }
    fn snapshot(&self) -> &Ui {
        self.mock.snapshot()
    }
    fn refresh(&mut self) {
        self.reads += 1;
        if self.reads > 1
            && let Some(ui) = self.settled.take()
        {
            self.mock = Mock::new(ui, Vec::new());
        }
    }
    fn advance(&mut self, until: u64) {
        self.mock.advance(until)
    }
    fn dispatch(&mut self, e: Effect) -> Result<(), DispatchError> {
        std::thread::sleep(self.slow);
        let r = match self.fails {
            Some(e) => Err(e),
            None => self.mock.dispatch(e.clone()),
        };
        self.log
            .push(format!("{e:?} {}", if r.is_ok() { "ok" } else { "FAILED" }));
        if r != Err(DispatchError::Denied) && self.fails.is_none() {
            self.sent.borrow_mut().push(e);
        }
        if self.sent.borrow().len() == 2
            && let Some(node) = self.second.take()
        {
            let mut ui = self.mock.snapshot().clone();
            ui.nodes.push(node);
            self.mock = Mock::new(ui, Vec::new());
        }
        r
    }
}

impl Platform for Desk {
    fn platform(&self) -> &'static str {
        "linux"
    }
    fn other_windows(&mut self) -> String {
        String::new()
    }
    fn watch_files(&mut self, _: Vec<String>) {}
    fn drain_log(&mut self) -> Vec<String> {
        std::mem::take(&mut self.log)
    }
    fn can_open(&mut self, name: &str) -> bool {
        self.apps.iter().any(|a| a.eq_ignore_ascii_case(name))
    }
}

type Hook = Box<dyn Fn(usize)>;

/// Gives its replies in order (the last one repeats; `Err` is a failed call) in 8-character pieces.
struct Script {
    replies: RefCell<VecDeque<Result<String, String>>>,
    asked: RefCell<Vec<String>>,
    truncated: bool,
    /// Called with the number of the call (from 1), and after every piece of text.
    on_call: Hook,
    on_text: Hook,
    /// Time before the reply, on a clock that does not see the callback (as a model on its own
    /// thread reports it).
    net: Duration,
    /// Report the time in the callback as part of the call, as a plain HTTP client does.
    counts_steps: bool,
}

fn script(replies: &[&str]) -> Script {
    Script {
        replies: RefCell::new(replies.iter().map(|r| Ok(r.to_string())).collect()),
        asked: RefCell::default(),
        truncated: false,
        on_call: Box::new(|_| ()),
        on_text: Box::new(|_| ()),
        net: Duration::ZERO,
        counts_steps: false,
    }
}

impl Script {
    fn next(&self, messages: &[Msg]) -> anyhow::Result<String> {
        self.asked.borrow_mut().push(messages[0].text.clone());
        (self.on_call)(self.asked.borrow().len());
        let mut replies = self.replies.borrow_mut();
        let r = if replies.len() > 1 {
            replies.pop_front().unwrap()
        } else {
            replies[0].clone()
        };
        r.map_err(anyhow::Error::msg)
    }
}

impl Model for Script {
    fn name(&self) -> String {
        "script".into()
    }
    fn complete(&self, _: &str, messages: &[Msg]) -> anyhow::Result<Reply> {
        Ok(Reply {
            text: self.next(messages)?,
            ..Reply::default()
        })
    }
    fn stream(
        &self,
        _: &str,
        messages: &[Msg],
        on_text: &mut dyn FnMut(&str) -> bool,
    ) -> anyhow::Result<Reply> {
        let start = std::time::Instant::now();
        let text = self.next(messages)?;
        std::thread::sleep(self.net);
        let net = start.elapsed();
        let mut sent = String::new();
        let chars: Vec<char> = text.chars().collect();
        for (i, piece) in chars.chunks(8).enumerate() {
            let piece: String = piece.iter().collect();
            sent.push_str(&piece);
            if !on_text(&piece) {
                break;
            }
            (self.on_text)(i);
        }
        Ok(Reply {
            text: sent,
            truncated: self.truncated,
            ms: if self.counts_steps { start.elapsed() } else { net }.as_millis() as u64,
            ..Reply::default()
        })
    }
}

/// Answers with its verdicts in order (the last one repeats) and keeps what it was asked.
struct Checker {
    verdicts: Vec<Verdict>,
    early: Option<(Verdict, u64)>,
    asked: Rc<RefCell<Vec<String>>>,
    on_check: Hook,
}

fn checker(verdicts: &[Verdict]) -> Checker {
    Checker {
        verdicts: verdicts.to_vec(),
        early: None,
        asked: Rc::default(),
        on_check: Box::new(|_| ()),
    }
}

impl Decider for Checker {
    fn name(&self) -> &'static str {
        "test"
    }
    fn is_done(&mut self, task: &str, _: &str) -> anyhow::Result<Decision> {
        self.asked.borrow_mut().push(task.into());
        (self.on_check)(self.asked.borrow().len());
        let verdict = if self.verdicts.len() > 1 {
            self.verdicts.remove(0)
        } else {
            self.verdicts[0]
        };
        Ok(Decision {
            verdict,
            why: "because".into(),
            ms: 0,
            tokens: 0,
        })
    }
    fn early(&self, _: &str, _: &str) -> Option<std::sync::mpsc::Receiver<Verdict>> {
        let (v, ms) = self.early?;
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(ms));
            let _ = tx.send(v);
        });
        Some(rx)
    }
}

const NEXT: &str = r#"{"exists":{"role":"button","name":"Next"}}"#;
const NOWHERE: &str = r#"{"exists":{"name":"Nowhere"}}"#;
const TAB: &str = r#"{"key":{"window":"w","chord":"Tab"}}"#;
const HELLO: &str = r#"{"type":{"window":"w","text":"Hello"}}"#;

fn ui() -> Ui {
    Ui {
        window: Some("w".into()),
        app: Some("w".into()),
        nodes: vec![Node::new(1, "button", "Next")],
        ..Ui::default()
    }
}

fn program(steps: &str, goal: &str, finishes: bool) -> String {
    format!(
        r#"{{"note":"n","program":{{"version":1,"steps":[{steps}],"goal":{goal}}},"finishes_task":{finishes}}}"#
    )
}

fn turns(max_turns: u32) -> Options {
    Options {
        max_turns,
        prewarm: false,
        ..Options::default()
    }
}

fn go(desk: &mut Desk, model: &Script, checker: &mut dyn Decider, opts: &Options) -> Outcome {
    run_task(desk, model, checker, &mut AllowAll, "do it", opts, &mut |_| ())
}

fn typed(sent: &Effects) -> usize {
    sent.borrow()
        .iter()
        .filter(|e| matches!(e, Effect::Type { .. }))
        .count()
}

/// An option set with a Stop flag, and the flag.
fn stoppable(max_turns: u32) -> (Options, Arc<AtomicBool>) {
    let flag = Arc::new(AtomicBool::new(false));
    let opts = Options {
        cancel: Some(flag.clone()),
        ..turns(max_turns)
    };
    (opts, flag)
}

fn press(flag: &Arc<AtomicBool>) -> impl Fn() + 'static {
    let flag = flag.clone();
    move || flag.store(true, Ordering::Relaxed)
}

// ---- the plan check -------------------------------------------------------------------------

#[test]
fn a_no_or_a_hesitation_is_never_consent() {
    for reply in [
        "Wait, no.",
        "Um, no.",
        "Actually, no.",
        "Hmm, no",
        "Wait.",
        "Okay, wait.",
        "Just wait",
        "please wait",
        "Hmm.",
        "hmm",
        "Uh",
        "Actually...",
        "Yes... no, wait",
        "yes, wait, no",
        "Yes, but",
        "don’t",
        "No, no, cancel it",
    ] {
        assert_eq!(interpret(reply), PlanDecision::Reject, "{reply:?}");
    }
}

#[test]
fn every_way_to_say_yes_is_one() {
    for reply in [
        "Yes, go ahead and do it.",
        "Go ahead, yes.",
        "Yes, that's fine, go ahead.",
        "Vas-y",
        "vas-y !",
        "d’accord",
        "D’accord.",
        "Um, yes",
        "Actually, yes.",
        "Yes please",
    ] {
        assert_eq!(interpret(reply), PlanDecision::Approve, "{reply:?}");
    }
}

#[test]
fn a_correction_keeps_its_characters() {
    for (reply, want) in [
        ("No, use C++", "use C++"),
        ("No, use 20%", "use 20%"),
        ("No, /home/demo", "/home/demo"),
        ("No - use .bashrc.", "use .bashrc"),
        ("no... use the light theme!", "use the light theme"),
        ("Yes, but go right", "go right"),
    ] {
        assert_eq!(interpret(reply), PlanDecision::Change(want.into()), "{reply:?}");
    }
}

#[test]
fn plan_first_aid_training_is_the_task() {
    assert_eq!(
        wants_plan("Plan first aid training in Calendar"),
        (false, "Plan first aid training in Calendar".into())
    );
    assert_eq!(
        wants_plan("Plan first: aid the user"),
        (true, "aid the user".into())
    );
    assert_eq!(wants_plan("plan first open Files"), (true, "open Files".into()));
}

/// Answers plans in order; `before` runs while the user is looking at the plan.
struct Answers(Vec<PlanDecision>, u32, Box<dyn Fn()>);
impl PlanApprover for Answers {
    fn review(&mut self, _: &PlanRequest) -> PlanDecision {
        self.1 += 1;
        (self.2)();
        self.0.remove(0)
    }
}
fn answers(a: &[PlanDecision]) -> Answers {
    Answers(a.to_vec(), 0, Box::new(|| ()))
}

fn checked(
    desk: &mut Desk,
    model: &Script,
    who: &mut Answers,
    task: &str,
    opts: &Options,
    log: &mut dyn FnMut(&str),
) -> (Outcome, Option<PlanReport>) {
    let plan = PlanCheck {
        approver: who,
        always: true,
        model: None,
    };
    run_task_checked(
        desk,
        model,
        &mut Offline,
        &mut AllowAll,
        Some(plan),
        task,
        opts,
        log,
    )
}

#[test]
fn a_corrected_plan_does_not_open_the_first_app() {
    let mut desk = Desk::new(ui());
    desk.apps = vec!["Calculator"];
    let model = script(&["I'll open Calculator.", "I'll open Settings.", r#"{"fail":"x"}"#]);
    let change = PlanDecision::Change("open Settings instead".into());
    let mut who = answers(&[change, PlanDecision::Approve]);
    checked(
        &mut desk,
        &model,
        &mut who,
        "Open Calculator",
        &turns(1),
        &mut |_| (),
    );
    assert_eq!(*desk.sent.borrow(), []);
    // Without a correction the app opens at once, as before.
    let mut desk = Desk::new(ui());
    desk.apps = vec!["Calculator"];
    let model = script(&["I'll open Calculator.", r#"{"fail":"x"}"#]);
    let mut who = answers(&[PlanDecision::Approve]);
    checked(
        &mut desk,
        &model,
        &mut who,
        "Open Calculator",
        &turns(1),
        &mut |_| (),
    );
    assert_eq!(*desk.sent.borrow(), [Effect::Open("Calculator".into())]);
}

#[test]
fn no_agreement_on_a_plan_is_not_a_model_failure() {
    let change = PlanDecision::Change("other".into());
    let mut who = answers(&[change.clone(), change.clone(), change]);
    let (out, _) = checked(
        &mut Desk::new(ui()),
        &script(&["I'll do it."]),
        &mut who,
        "x",
        &turns(1),
        &mut |_| (),
    );
    assert_eq!(out.end, End::Refused);
    assert_eq!(
        out.user_text(),
        "We did not agree on a plan, so nothing was changed."
    );
}

#[test]
fn stop_while_planning_is_a_stop() {
    // The call fails because of the Stop, or returns in spite of it: nobody is asked.
    for reply in [
        Err("stopped by the user".to_string()),
        Ok("I'll do it.".to_string()),
    ] {
        let (opts, flag) = stoppable(1);
        let mut model = script(&["x"]);
        model.replies = RefCell::new([reply].into());
        let stop = press(&flag);
        model.on_call = Box::new(move |_| stop());
        let mut who = answers(&[PlanDecision::Approve]);
        let (out, _) = checked(&mut Desk::new(ui()), &model, &mut who, "x", &opts, &mut |_| ());
        assert_eq!((out.end, who.1), (End::Stopped, 0));
        assert_eq!(out.user_text(), "Stopped.");
    }
    // And while the user is looking at the plan.
    let (opts, flag) = stoppable(1);
    let mut who = Answers(vec![PlanDecision::Reject], 0, Box::new(press(&flag)));
    let (out, _) = checked(
        &mut Desk::new(ui()),
        &script(&["I'll do it."]),
        &mut who,
        "x",
        &opts,
        &mut |_| (),
    );
    assert_eq!(out.end, End::Stopped);
}

#[test]
fn a_second_plan_sees_the_screen_of_now() {
    struct Switching(Desk, Rc<RefCell<bool>>);
    impl Backend for Switching {
        fn now(&self) -> u64 {
            self.0.now()
        }
        fn refresh(&mut self) {
            if *self.1.borrow() {
                self.0.mock = Mock::new(
                    Ui {
                        app: Some("newapp".into()),
                        ..ui()
                    },
                    Vec::new(),
                );
            }
        }
        fn snapshot(&self) -> &Ui {
            self.0.snapshot()
        }
        fn advance(&mut self, until: u64) {
            self.0.advance(until)
        }
        fn dispatch(&mut self, e: Effect) -> Result<(), DispatchError> {
            self.0.dispatch(e)
        }
    }
    impl Platform for Switching {
        fn platform(&self) -> &'static str {
            "linux"
        }
        fn other_windows(&mut self) -> String {
            String::new()
        }
        fn watch_files(&mut self, _: Vec<String>) {}
        fn drain_log(&mut self) -> Vec<String> {
            Vec::new()
        }
    }
    let switched = Rc::new(RefCell::new(false));
    let mut desk = Switching(Desk::new(ui()), switched.clone());
    let model = script(&["I'll do it."]);
    let mut who = Answers(
        vec![
            PlanDecision::Change("the app in front".into()),
            PlanDecision::Reject,
        ],
        0,
        Box::new(move || *switched.borrow_mut() = true),
    );
    let plan = PlanCheck {
        approver: &mut who,
        always: true,
        model: None,
    };
    run_task_checked(
        &mut desk,
        &model,
        &mut Offline,
        &mut AllowAll,
        Some(plan),
        "x",
        &turns(1),
        &mut |_| (),
    );
    assert!(
        model.asked.borrow()[1].contains("APP IN FRONT: newapp"),
        "{:?}",
        model.asked
    );
}

#[test]
fn a_plan_that_cannot_be_made_is_not_put_to_the_user() {
    for reply in [
        "I can't pay your bill because I need your card number.",
        r#"{"cannot": "I can't pay your bill because I need your card number."}"#,
    ] {
        let mut who = answers(&[PlanDecision::Approve]);
        let mut desk = Desk::new(ui());
        let (out, _) = checked(
            &mut desk,
            &script(&[reply]),
            &mut who,
            "Pay my bill",
            &turns(1),
            &mut |_| (),
        );
        assert_eq!((out.end, who.1), (End::GaveUp, 0), "{reply}");
        assert_eq!(
            out.user_text(),
            "I can't pay your bill because I need your card number."
        );
    }
}

#[test]
fn a_plan_put_to_the_user_is_not_a_step_in_the_pill() {
    let mut steps = Vec::new();
    let mut who = answers(&[PlanDecision::Reject]);
    checked(
        &mut Desk::new(ui()),
        &script(&["I'll do it."]),
        &mut who,
        "x",
        &turns(1),
        &mut |l| {
            if let Some(UiEvent::Step { title, .. }) = UiEvent::from_progress(l) {
                steps.push(title);
            }
        },
    );
    assert_eq!(steps, Vec::<String>::new());
}

// ---- opening an app ahead of the planner ----------------------------------------------------

#[test]
fn an_app_is_opened_ahead_only_when_the_task_plainly_says_so() {
    let opened = |task: &str| {
        let mut desk = Desk::new(ui());
        desk.apps = vec!["Calculator", "Settings"];
        run_task(
            &mut desk,
            &script(&[r#"{"fail":"x"}"#]),
            &mut checker(&[Verdict::Uncertain]),
            &mut AllowAll,
            task,
            &turns(1),
            &mut |_| (),
        );
        !desk.sent.borrow().is_empty()
    };
    for task in [
        "Open Calculator only if Settings is already open",
        "Open Calculator, but only if Settings is open",
        "Open Calculator for me if Settings is open",
        "Open Calculator Plus",
        "Open Settings when the download is done",
    ] {
        assert!(!opened(task), "{task}");
    }
    for task in [
        "Open Calculator",
        "Open the calculator app please.",
        "Open Calculator and tell me if 7 is prime",
        "Open Settings, turn on dark theme",
        "open Settings and then turn on Dark theme",
    ] {
        assert!(opened(task), "{task}");
    }
}

// ---- reading the reply ----------------------------------------------------------------------

#[test]
fn a_reply_that_is_already_wrong_runs_nothing() {
    let steps_first_null = program(&format!("null,{TAB}"), NEXT, true);
    let version_2 = program(TAB, NEXT, true).replace(r#""version":1"#, r#""version":2"#);
    let fail_first = program(TAB, NEXT, true).replacen('{', r#"{"fail":"Need clarification","#, 1);
    let twice = program(
        r#"{"key":{"window":"w","chord":"Tab","chord":"Space"}}"#,
        NEXT,
        true,
    );
    for stream in [true, false] {
        for (reply, end) in [
            (&steps_first_null, End::OutOfTurns),
            (&version_2, End::OutOfTurns),
            (&fail_first, End::GaveUp),
            (&twice, End::OutOfTurns),
        ] {
            let mut desk = Desk::new(ui());
            let opts = Options { stream, ..turns(1) };
            let out = go(
                &mut desk,
                &script(&[reply]),
                &mut checker(&[Verdict::Confirmed]),
                &opts,
            );
            assert_eq!(*desk.sent.borrow(), [], "stream={stream} {reply}");
            assert_eq!(out.end, end, "stream={stream} {reply}");
        }
    }
}

#[test]
fn braces_in_prose_do_not_hide_the_reply() {
    let v = extract_json(r#"I considered {several options} and {"these"}. {"done":"Ready."}"#).unwrap();
    assert_eq!(v["done"], "Ready.");
    // A broken object is not replaced by something found inside it.
    assert_eq!(extract_json(r#"{"program":{"steps":[{"open":"X"}]"#), None);
    let reply = format!("Using the {{role}} query: {}", program(TAB, NEXT, true));
    let mut desk = Desk::new(ui());
    let out = go(
        &mut desk,
        &script(&[&reply]),
        &mut checker(&[Verdict::Confirmed]),
        &turns(1),
    );
    assert_eq!((out.end, desk.sent.borrow().len()), (End::Done, 1));
}

#[test]
fn a_cut_off_reply_is_named_as_such() {
    let mut model = script(&[r#"{"note":"n","program":{"version":1,"steps":[{"open":"Calc"#]);
    model.truncated = true;
    go(&mut Desk::new(ui()), &model, &mut Offline, &turns(2));
    assert!(model.asked.borrow()[1].contains("token limit"));
}

#[test]
fn unusable_replies_end_the_run_after_three() {
    let two = program(&format!("{TAB},{TAB}"), NEXT, true);
    for (reply, mode) in [("no JSON here", Mode::Segments), (two.as_str(), Mode::Step)] {
        let opts = Options { mode, ..turns(12) };
        let out = go(&mut Desk::new(ui()), &script(&[reply]), &mut Offline, &opts);
        assert_eq!((out.end, out.model_calls), (End::Failed, 3), "{reply}");
    }
}

#[test]
fn step_mode_counts_actions_inside_if_and_while() {
    let opts = Options {
        mode: Mode::Step,
        ..turns(1)
    };
    let sent = |steps: &str| {
        let mut desk = Desk::new(ui());
        go(
            &mut desk,
            &script(&[&program(steps, NEXT, true)]),
            &mut Offline,
            &opts,
        );
        desk.sent.borrow().len()
    };
    assert_eq!(
        sent(&format!(
            r#"{{"if":{{"test":{{"window":"w"}},"then":[{TAB},{TAB}]}}}}"#
        )),
        0
    );
    assert_eq!(
        sent(&format!(
            r#"{{"while":{{"test":{{"window":"w"}},"max":3,"body":[{TAB}]}}}}"#
        )),
        0
    );
    assert_eq!(
        sent(&format!(
            r#"{{"if":{{"test":{{"window":"w"}},"then":[{TAB}],"else":[{TAB}]}}}}"#
        )),
        1
    );
}

// ---- text is typed once ---------------------------------------------------------------------

#[test]
fn typed_text_is_not_typed_again_after_any_kind_of_failure() {
    let failed = program(HELLO, NOWHERE, true);
    let inside_if = format!(r#"{{"if":{{"test":{{"window":"w"}},"then":[{HELLO}]}}}}"#);
    for (what, replies) in [
        (
            "invalid goal",
            vec![program(HELLO, "null", true), program(HELLO, NEXT, true)],
        ),
        (
            "invalid later step",
            vec![
                program(&format!(r#"{HELLO},{{"key":1}}"#), NEXT, true),
                program(HELLO, NEXT, true),
            ],
        ),
        (
            "inside an if",
            vec![failed.clone(), program(&inside_if, NEXT, true)],
        ),
        (
            "after prose",
            vec![failed.clone(), "Let me think.".into(), program(HELLO, NEXT, true)],
        ),
    ] {
        let mut desk = Desk::new(ui());
        let replies: Vec<&str> = replies.iter().map(String::as_str).collect();
        go(
            &mut desk,
            &script(&replies),
            &mut checker(&[Verdict::Confirmed]),
            &turns(replies.len() as u32),
        );
        assert_eq!(typed(&desk.sent), 1, "{what}");
    }
}

#[test]
fn text_whose_delivery_is_unknown_is_not_typed_again() {
    let mut desk = Desk::with(Mock::new(ui(), vec![Event::at(0, Change::LoseNextAck)]));
    let model = script(&[&program(HELLO, NEXT, true)]);
    go(&mut desk, &model, &mut checker(&[Verdict::Confirmed]), &turns(2));
    assert_eq!(typed(&desk.sent), 1);
    assert!(model.asked.borrow()[1].contains("nobody can tell whether this step took effect"));
}

#[test]
fn what_an_invalid_program_did_is_a_turn() {
    let mut desk = Desk::new(ui());
    desk.slow = Duration::from_millis(30);
    let out = go(
        &mut desk,
        &script(&[&program(HELLO, "null", true)]),
        &mut Offline,
        &turns(1),
    );
    assert_eq!(out.turns.len(), 1);
    assert_eq!(out.turns[0].actions.len(), 1);
    assert!(out.timing.run_ms >= 30, "{:?}", out.timing);
}

// ---- Stop -----------------------------------------------------------------------------------

#[test]
fn what_a_stopped_run_did_stays_with_it() {
    let mut desk = Desk::new(ui());
    let (opts, flag) = stoppable(3);
    let mut model = script(&[&program(&format!("{HELLO},{HELLO}"), NEXT, true)]);
    let (sent, stop) = (desk.sent.clone(), press(&flag));
    model.on_text = Box::new(move |_| {
        if !sent.borrow().is_empty() {
            stop();
        }
    });
    let out = go(&mut desk, &model, &mut Offline, &opts);
    assert_eq!((out.end, typed(&desk.sent)), (End::Stopped, 1));
    assert_eq!(out.turns.len(), 1);
    assert!(out.turns[0].actions[0].contains("Hello"));
    let next = go(
        &mut desk,
        &script(&[&program(TAB, NEXT, true)]),
        &mut checker(&[Verdict::Confirmed]),
        &turns(1),
    );
    assert_eq!(next.turns[0].actions.len(), 1, "{:?}", next.turns);
}

#[test]
fn stop_during_the_check_is_a_stop() {
    let done = r#"{"done":"Dark theme is on."}"#.to_string();
    for reply in [done, program(TAB, NEXT, true)] {
        for verdict in [Verdict::Confirmed, Verdict::Uncertain, Verdict::Contradicted] {
            let (opts, flag) = stoppable(1);
            let mut check = checker(&[verdict]);
            let stop = press(&flag);
            check.on_check = Box::new(move |_| stop());
            let out = go(&mut Desk::new(ui()), &script(&[&reply]), &mut check, &opts);
            assert_eq!((out.end, out.ok), (End::Stopped, false), "{verdict:?} {reply}");
            assert_eq!(out.user_text(), "Stopped.");
        }
    }
}

#[test]
fn nothing_is_asked_after_stop() {
    // Stop at a status line: the call that line announces is not made.
    for (at, calls, checks) in [("status: Thinking", 0, 0), ("status: Checking", 1, 0)] {
        let (opts, flag) = stoppable(3);
        let model = script(&[r#"{"done":"It is on."}"#]);
        let mut check = checker(&[Verdict::Confirmed]);
        let asked = check.asked.clone();
        let out = run_task(
            &mut Desk::new(ui()),
            &model,
            &mut check,
            &mut AllowAll,
            "x",
            &opts,
            &mut |l| {
                if l.starts_with(at) {
                    flag.store(true, Ordering::Relaxed);
                }
            },
        );
        assert_eq!(out.end, End::Stopped);
        assert_eq!(
            (model.asked.borrow().len(), asked.borrow().len()),
            (calls, checks),
            "{at}"
        );
    }
}

// ---- progress and giving up -----------------------------------------------------------------

#[test]
fn a_repeated_last_segment_is_checked_too() {
    // The planner only adds "finishes_task" on the same screen.
    let model = script(&[&program(TAB, NEXT, false), &program(TAB, NEXT, true)]);
    let mut check = checker(&[Verdict::Confirmed]);
    let out = go(&mut Desk::new(ui()), &model, &mut check, &turns(2));
    assert_eq!((out.end, check.asked.borrow().len()), (End::Done, 1));
}

#[test]
fn a_repeat_that_changes_the_screen_is_progress() {
    let mut desk = Desk::new(ui());
    desk.second = Some(Node::new(9, "label", "Complete"));
    let model = script(&[&program(TAB, NEXT, false)]);
    go(&mut desk, &model, &mut Offline, &turns(3));
    assert!(!model.asked.borrow()[2].contains("did not change"));
}

#[test]
fn a_failure_on_something_called_ok_is_a_failure() {
    let mut desk = Desk::new(ui());
    desk.fails = Some(DispatchError::Stale);
    let out = go(
        &mut desk,
        &script(&[&program(r#"{"open":"press ok now"}"#, NEXT, true)]),
        &mut Offline,
        &turns(12),
    );
    assert_eq!((out.end, out.model_calls), (End::Failed, 3));
}

// ---- is it done? ----------------------------------------------------------------------------

#[test]
fn a_file_that_was_there_before_proves_nothing() {
    let mut before = ui();
    before.files.insert("~/notes.txt".into());
    let model = script(&[&program("", r#"{"file":"~/notes.txt"}"#, true)]);
    let mut check = checker(&[Verdict::Contradicted]);
    let out = go(&mut Desk::new(before), &model, &mut check, &turns(1));
    assert_eq!((out.ok, check.asked.borrow().len()), (false, 1));
}

#[test]
fn the_check_after_done_gets_the_steps_and_the_answer() {
    let model = script(&[&program(TAB, NEXT, false), r#"{"done":"The battery is at 12%."}"#]);
    let mut check = checker(&[Verdict::Confirmed]);
    go(&mut Desk::new(ui()), &model, &mut check, &turns(2));
    let asked = check.asked.borrow();
    assert!(
        asked[0].contains("STEPS THE AGENT RAN") && asked[0].contains("Tab"),
        "{asked:?}"
    );
    assert!(asked[0].contains("The battery is at 12%."), "{asked:?}");
}

#[test]
fn a_question_is_not_finished_by_the_screen_alone() {
    let model = script(&[&program(TAB, NEXT, false), r#"{"done":"12%."}"#]);
    let mut check = checker(&[Verdict::Contradicted]);
    check.early = Some((Verdict::Confirmed, 0));
    let out = run_task(
        &mut Desk::new(ui()),
        &model,
        &mut check,
        &mut AllowAll,
        "What is the battery level?",
        &turns(2),
        &mut |_| (),
    );
    assert_eq!((out.ok, check.asked.borrow().len()), (false, 1));
}

#[test]
fn a_confirmed_segment_does_not_need_the_next_reply() {
    for next in [Err("HTTP 503".to_string()), Ok("no JSON here".to_string())] {
        let model = script(&["x"]);
        *model.replies.borrow_mut() = [Ok(program(TAB, NEXT, false)), next].into();
        let mut check = checker(&[Verdict::Uncertain]);
        check.early = Some((Verdict::Confirmed, 0));
        let mut desk = Desk::new(ui());
        let out = go(&mut desk, &model, &mut check, &turns(3));
        assert_eq!((out.end, desk.sent.borrow().len()), (End::Done, 1));
    }
}

#[test]
fn a_verdict_outside_the_schema_is_uncertain() {
    let verdict = |reply: &str| {
        let model = script(&[reply]);
        ModelDecider { model: &model }
            .is_done("x", "view")
            .unwrap()
            .verdict
    };
    assert_eq!(
        verdict(r#"{"verdict":"confirmed","why":false}"#),
        Verdict::Uncertain
    );
    assert_eq!(
        verdict(r#"{"verdict":"confirmed","why":"seen"}"#),
        Verdict::Confirmed
    );
    assert_eq!(verdict(r#"{"verdict":"confirmed"}"#), Verdict::Confirmed);
}

#[test]
fn the_goal_the_prompt_teaches_for_a_launch_is_false_on_an_empty_desktop() {
    let prompt = parachute_core::agent::prompt::SYSTEM;
    let at = prompt
        .find("when the VIEW says (no focused window), use ")
        .unwrap();
    let goal = prompt[at..]
        .split_once("use ")
        .unwrap()
        .1
        .split_once(". ")
        .unwrap()
        .0;
    assert_eq!(
        Predicate::parse(goal).unwrap().eval(&Ui::default()),
        Truth::False,
        "{goal}"
    );
}

// ---- time and counts ------------------------------------------------------------------------

#[test]
fn a_failed_model_call_is_counted() {
    let mut model = script(&["x"]);
    model.replies = RefCell::new([Err("HTTP 500".to_string())].into());
    let out = go(&mut Desk::new(ui()), &model, &mut Offline, &turns(3));
    assert_eq!((out.end, out.model_calls), (End::ModelError, 1));
}

#[test]
fn the_first_action_is_after_the_approval() {
    struct SlowYes;
    impl Approver for SlowYes {
        fn approve(&mut self, _: &str) -> bool {
            std::thread::sleep(Duration::from_millis(60));
            true
        }
    }
    let mut screen = ui();
    screen.nodes.push(Node::new(2, "button", "Send"));
    let send = r#"{"act":{"window":"w","target":{"role":"button","name":"Send"},"action":"click"}}"#;
    let out = run_task(
        &mut Desk::new(screen),
        &script(&[&program(send, NEXT, true)]),
        &mut checker(&[Verdict::Confirmed]),
        &mut SlowYes,
        "x",
        &turns(1),
        &mut |_| (),
    );
    assert!(out.timing.first_action_ms >= 60, "{:?}", out.timing);
}

#[test]
fn waiting_for_the_early_check_is_not_model_time() {
    let mut model = script(&[&program(TAB, NEXT, false), &program(TAB, NEXT, false)]);
    model.counts_steps = true;
    let mut check = checker(&[Verdict::Uncertain]);
    check.early = Some((Verdict::Uncertain, 80));
    let out = go(&mut Desk::new(ui()), &model, &mut check, &turns(2));
    assert!(out.timing.check_ms >= 75, "{:?}", out.timing);
    assert!(
        out.timing.model_ms + out.timing.check_ms <= out.ms,
        "{:?} {}",
        out.timing,
        out.ms
    );
    assert!(out.timing.model_ms < 60, "{:?}", out.timing);
}

#[test]
fn model_time_is_right_when_the_call_has_its_own_thread() {
    let mut desk = Desk::new(ui());
    desk.slow = Duration::from_millis(80);
    let mut model = script(&[&program(TAB, NEXT, true)]);
    model.net = Duration::from_millis(100);
    let out = go(&mut desk, &model, &mut checker(&[Verdict::Confirmed]), &turns(1));
    assert!((100..175).contains(&out.timing.model_ms), "{:?}", out.timing);
}

/// cross-core-opus N2: the steps hide typed text ("9 chars"). Without this line gpt-6.3-astra
/// doubted 18 of 20 finished tasks for it.
#[test]
fn the_checker_is_told_why_typed_text_is_hidden() {
    let system = parachute_core::agent::prompt::VERIFY_SYSTEM;
    assert!(system.contains("only as its length"), "{system}");
}

/// hunt-core-astra #30: absurd token counts are capped, not added up past the limit.
#[test]
fn absurd_token_counts_do_not_overflow() {
    struct Greedy;
    impl Model for Greedy {
        fn name(&self) -> String {
            "greedy".into()
        }
        fn complete(&self, _: &str, _: &[Msg]) -> anyhow::Result<Reply> {
            Ok(Reply {
                text: "no JSON here".into(),
                input_tokens: u64::MAX,
                output_tokens: u64::MAX,
                ..Reply::default()
            })
        }
    }
    let mut checker = checker(&[Verdict::Uncertain]);
    let out = run_task(
        &mut Desk::with(Mock::new(ui(), vec![])),
        &Greedy,
        &mut checker,
        &mut AllowAll,
        "x",
        &turns(2),
        &mut |_| (),
    );
    assert_eq!((out.input_tokens, out.output_tokens), (u64::MAX, u64::MAX));
}

/// A server that answers its connections one by one with (wait in ms, status line, type, body).
fn server(answers: Vec<(u64, &'static str, &'static str, &'static str)>) -> String {
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for (wait, status, kind, body) in answers {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let (mut line, mut length) = (String::new(), 0);
            while reader.read_line(&mut line).unwrap() > 2 {
                if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                    length = n.trim().parse().unwrap();
                }
                line.clear();
            }
            reader.read_exact(&mut vec![0; length]).unwrap();
            std::thread::sleep(Duration::from_millis(wait));
            let n = body.len();
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\ncontent-type: {kind}\r\ncontent-length: {n}\r\nconnection: close\r\n\r\n{body}"
            );
        }
    });
    url
}

#[test]
fn streamed_calls_count_cached_tokens_and_the_failed_first_try() {
    let sse = concat!(
        "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":50,\"cache_read_input_tokens\":3000,\"cache_creation_input_tokens\":1000}}}\n\n",
        "data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"hi\"}}\n\n",
        "data: {\"type\":\"message_stop\"}\n\n"
    );
    let url = server(vec![
        (90, "503 Busy", "text/plain", "busy"),
        (0, "200 OK", "text/event-stream", sse),
    ]);
    let model = HttpModel::new(parachute_core::agent::model::Api::Anthropic, &url, "k", "m");
    let ask = [Msg {
        user: true,
        text: "x".into(),
    }];
    let reply = model.stream("s", &ask, &mut |_| true).unwrap();
    assert_eq!(reply.input_tokens, 4050);
    assert!(reply.first_text_ms.unwrap() >= 90, "{reply:?}");
}

#[test]
fn a_claude_model_name_is_not_sent_to_openai() {
    let resolve = |vars: &[(&str, &str)]| {
        HttpModel::resolve(
            |n| vars.iter().find(|(k, _)| *k == n).map(|(_, v)| v.to_string()),
            None,
        )
        .unwrap()
        .model
    };
    let claude = ("ANTHROPIC_MODEL", "claude-x");
    assert_eq!(resolve(&[("OPENAI_API_KEY", "made-up"), claude]), "gpt-6.3-astra");
    assert_eq!(resolve(&[("ANTHROPIC_API_KEY", "made-up"), claude]), "claude-x");
}

/// smoke-040 #4: the battery level stood in the status bar, which only the first read showed, so
/// a right answer was "not confirmed".
#[test]
fn the_checker_gets_the_screen_an_answer_was_read_from() {
    let asked = |task: &str, settled: Option<Ui>| {
        let mut first = ui();
        first
            .nodes
            .push(Node::new(2, "text", "Battery charging, 100 percent."));
        let mut desk = Desk {
            settled,
            ..Desk::new(first)
        };
        let mut check = checker(&[Verdict::Confirmed]);
        let model = script(&[r#"{"done":"Your battery is at 100%."}"#]);
        let opts = Options::default();
        run_task(
            &mut desk,
            &model,
            &mut check,
            &mut AllowAll,
            task,
            &opts,
            &mut |_| (),
        );
        check.asked.take().pop().unwrap()
    };
    let gone = asked("What is my battery level", Some(ui()));
    assert!(gone.contains("SCREEN THE ANSWER WAS READ FROM"), "{gone}");
    assert!(gone.contains("100 percent"), "{gone}");
    // The same screen is not sent twice, and an action is judged by how the screen is now.
    assert!(!asked("What is my battery level", None).contains("100 percent"));
    assert!(!asked("Charge the battery", Some(ui())).contains("100 percent"));
}

// ---- what the person hears ------------------------------------------------------------------

/// The outcome of a run whose planner says `reply`, confirmed by the checker.
fn says(reply: serde_json::Value) -> Outcome {
    go(
        &mut Desk::new(ui()),
        &script(&[&reply.to_string()]),
        &mut checker(&[Verdict::Confirmed]),
        &turns(1),
    )
}

#[test]
fn an_answer_is_said_as_it_is() {
    for answer in [
        "Next meeting is at 3 pm.",
        "Now playing: Blue in Green by Miles Davis.",
        "Check-in is at 2 pm.",
        "Open until 9 pm.",
        "Search results show 3 flights under $200.",
        "Go 1.25 is installed.",
        "myProject.rs",
        "/etc/hosts",
        "ダークテーマはオンです。",
        "已打开深色主题！",
        "Your visit with Dr. Smith is at St. Mary's at 3 pm.",
        "Flight VN 253 leaves Mon. 4 Jan. at 9:10.",
    ] {
        let out = says(serde_json::json!({ "done": answer }));
        assert_eq!(out.user_text(), answer);
        assert_eq!(out.spoken_text(), answer);
    }
    // Orders are still not read to the person.
    for order in [
        "Next, open Settings.",
        "Then click Save.",
        "Now go to Display",
        "Click Show password",
        "Check whether it is on.",
        "Verify that dark theme is on.",
        "Open Settings and check that the theme is on",
    ] {
        assert_eq!(
            says(serde_json::json!({ "done": order })).user_text(),
            "Done.",
            "{order}"
        );
    }
}

#[test]
fn a_spoken_answer_stops_at_the_end_of_a_sentence() {
    let one = says(serde_json::json!({"done": "一つ目。二つ目。三つ目。"}));
    assert_eq!(one.spoken_text(), "一つ目。二つ目。");
    let two = says(serde_json::json!({"done": "No. It is off. Turn it on in Settings."}));
    assert_eq!(two.spoken_text(), "No. It is off.");
}

#[test]
fn a_reason_in_the_first_person_is_said_once() {
    for why in ["I'm unable to see a Wi-Fi switch.", "I am not signed in to eBay."] {
        assert_eq!(says(serde_json::json!({ "fail": why })).user_text(), why);
    }
}

// ---- the language, the view and the runtime -------------------------------------------------

fn screen(nodes: &[(&str, &str, u16)]) -> Ui {
    let nodes = nodes.iter().enumerate().map(|(i, (role, name, depth))| Node {
        depth: *depth,
        ..Node::new(i as u64 + 1, role, name)
    });
    Ui {
        nodes: nodes.collect(),
        ..ui()
    }
}

fn click(ui: Ui, target: &str) -> Result<Vec<Effect>, Reason> {
    let src = format!(
        r#"{{"version":1,"steps":[{{"act":{{"window":"w","target":{target},"action":"click"}}}}],"goal":{{"window":"w"}}}}"#
    );
    let program = Program::parse(&src).unwrap();
    let mut desk = Desk::new(ui);
    let r = Session::new(&program, &mut desk)
        .run()
        .map(|_| ())
        .map_err(|f| f.reason);
    r.map(|()| desk.sent.borrow().clone())
}

fn clicked(id: u64) -> Result<Vec<Effect>, Reason> {
    Ok(vec![Effect::Act {
        window: "w".into(),
        id,
        action: parachute_core::Action::Click,
    }])
}

#[test]
fn a_name_copied_from_the_view_finds_its_node() {
    for name in [
        "3:00\u{202f}PM",
        "9:00\u{200a}AM",
        "Add\u{a0}to cart",
        "\u{200e}+84 90 123",
        "Zero\u{200b}width",
        "Place\norder",
        "Plain \"name\"",
    ] {
        let ui = screen(&[("button", name, 0)]);
        let text = view::render(&ui, 50);
        let shown = text
            .lines()
            .nth(1)
            .unwrap()
            .trim()
            .strip_prefix("button ")
            .unwrap();
        let target = format!(r#"{{"role":"button","name":{shown}}}"#);
        assert_eq!(click(ui, &target), clicked(1), "{shown}");
    }
    // And one typed with a plain space.
    let ui = screen(&[("button", "3:00\u{202f}PM", 0)]);
    assert_eq!(click(ui, r#"{"name":"3:00 PM"}"#), clicked(1));
}

#[test]
fn a_name_that_ends_in_dots_is_itself() {
    let ui = screen(&[
        ("menuitem", "Open File Location", 0),
        ("menuitem", "Open File…", 0),
    ]);
    assert_eq!(click(ui.clone(), r#"{"name":"Open File…"}"#), clicked(2));
    assert_eq!(click(ui, r#"{"name":"Open Fil…"}"#), Err(Reason::Ambiguous));
}

#[test]
fn a_switch_position_is_shown_under_its_name() {
    let shown = |parent: &str, child: &str| {
        let text = view::render(&screen(&[("group", parent, 0), ("text", child, 1)]), 250);
        text.lines().any(|l| l.trim_start().starts_with("text "))
    };
    for (parent, child) in [
        ("Offline maps", "Off"),
        ("Only on Wi-Fi", "On"),
        ("iPhone 15 cart item", "1"),
        ("Notifications", "No"),
        ("Turn on", "on"),
    ] {
        assert!(shown(parent, child), "{parent} > {child}");
    }
    assert!(!shown("Offline maps", "Offline maps"));
    assert!(!shown("Offline maps, 3 items", "Offline maps"));
}

#[test]
fn a_twin_of_a_node_that_is_not_shown_says_its_number() {
    // Row A sits in a branch that is too long for the budget; B and C fit.
    let long = "x".repeat(110);
    let nodes = [
        ("group", long.as_str(), 0),
        ("group", &long, 1),
        ("button", "More", 2),
        ("button", "More", 0),
        ("button", "More", 0),
    ];
    let ui = screen(&nodes);
    let text = view::render(&ui, 4);
    let twins: Vec<&str> = text.lines().filter(|l| l.contains("button \"More\"")).collect();
    assert_eq!(
        twins,
        ["  button \"More\" nth=2", "  button \"More\" nth=3"],
        "{text}"
    );
    assert_eq!(click(ui.clone(), r#"{"name":"More","nth":3}"#), clicked(5));
    // Nothing is added while all are shown.
    assert!(!view::render(&ui, 50).contains("nth="));
}

#[test]
fn disabled_can_be_asked_for_as_it_is_shown() {
    let mut off = ui();
    off.nodes[0].states.clear();
    assert!(view::render(&off, 9).contains("[disabled]"));
    let is = |state: &str, ui: &Ui| {
        Predicate::parse(&format!(r#"{{"exists":{{"name":"Next","state":"{state}"}}}}"#))
            .unwrap()
            .eval(ui)
    };
    assert_eq!(
        (is("disabled", &off), is("enabled", &off)),
        (Truth::True, Truth::False)
    );
    assert_eq!(
        (is("disabled", &ui()), is("enabled", &ui())),
        (Truth::False, Truth::True)
    );
}

#[test]
fn nth_in_a_test_means_that_match() {
    let mut two = screen(&[("button", "More", 0), ("button", "More", 0)]);
    two.focus = Some(1);
    let test = |p: &str, ui: &Ui| Predicate::parse(p).unwrap().eval(ui);
    let second = r#"{"exists":{"name":"More","nth":2}}"#;
    assert_eq!(test(second, &two), Truth::True);
    assert_eq!(test(second, &screen(&[("button", "More", 0)])), Truth::False);
    assert_eq!(test(r#"{"focus":{"name":"More","nth":2}}"#, &two), Truth::False);
    assert_eq!(test(r#"{"focus":{"name":"More","nth":1}}"#, &two), Truth::True);
}

#[test]
fn the_terminal_is_shown_without_a_tree() {
    let ui = Ui {
        unavailable: true,
        terminal: Some("remaining: 27".into()),
        ..ui()
    };
    let text = view::render(&ui, 50);
    assert!(
        text.contains("unavailable") && text.contains("remaining: 27"),
        "{text}"
    );
}

#[test]
fn white_space_can_be_typed() {
    let parse = |text: &str| {
        let step = serde_json::json!({"type": {"window": "w", "text": text}}).to_string();
        Step::parse_one(&step, &mut MAX_PROGRAM_STEPS.clone())
    };
    assert!(parse(" ").is_ok() && parse("\n").is_ok());
    assert!(parse("").is_err());
}

#[test]
fn the_mock_takes_a_window_by_app_or_in_any_case() {
    let mut mock = Mock::new(
        Ui {
            window: Some("Doc".into()),
            app: Some("Editor".into()),
            ..Ui::default()
        },
        Vec::new(),
    );
    for window in ["Doc", "doc", "Editor"] {
        let key = Effect::Key {
            window: window.into(),
            chord: "Tab".into(),
        };
        assert_eq!(mock.dispatch(key), Ok(()), "{window}");
    }
}

#[test]
fn a_match_read_after_the_deadline_is_too_late() {
    /// Every read but the first takes 80 ms; the node is there from `appears` on.
    struct SlowReads {
        now: u64,
        appears: u64,
        reads: u32,
        ui: Ui,
    }
    impl Backend for SlowReads {
        fn now(&self) -> u64 {
            self.now
        }
        fn refresh(&mut self) {
            self.reads += 1;
            if self.reads > 1 || self.appears == 0 {
                self.now += 80;
            }
            self.ui.nodes = if self.now >= self.appears {
                ui().nodes
            } else {
                Vec::new()
            };
        }
        fn snapshot(&self) -> &Ui {
            &self.ui
        }
        fn advance(&mut self, until: u64) {
            self.now = until;
        }
        fn dispatch(&mut self, _: Effect) -> Result<(), DispatchError> {
            Ok(())
        }
    }
    let wait = format!(
        r#"{{"version":1,"steps":[{{"wait_until":{{"test":{NEXT},"timeout_ms":25}}}}],"goal":{NEXT}}}"#
    );
    let program = Program::parse(&wait).unwrap();
    let run = |appears| {
        let backend = SlowReads {
            now: 0,
            appears,
            reads: 0,
            ui: ui(),
        };
        Session::new(&program, backend)
            .run()
            .map(|_| ())
            .map_err(|f| f.reason)
    };
    assert_eq!(run(100), Err(Reason::Timeout));
    // What is there at entry counts, however slow the read.
    assert_eq!(run(0), Ok(()));
}
