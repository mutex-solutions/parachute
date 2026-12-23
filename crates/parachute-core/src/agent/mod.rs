//! The agent loop, shared by every platform: observe → plan a segment → run it
//! locally → repeat, then verify the end state independently.
pub mod aloud;
pub mod ask;
pub mod confidential;
pub mod consent;
pub mod decider;
pub mod fastpath;
pub mod http_error;
pub mod maps;
pub mod model;
pub mod partial;
pub mod plan;
pub mod policy;
pub mod private;
pub mod prompt;
pub mod risk;
pub mod say;
pub mod segment;
mod shell_known;
pub mod shell_line;
mod shell_words;
pub mod sse;

use crate::{Backend, Program, view};
use decider::{Decider, Verdict};
use model::{Model, Msg, extract_json};
use policy::Approver;
use serde::Serialize;
use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

/// What each platform plugs in on top of the runtime's `Backend`.
pub trait Platform: Backend {
    /// "linux", "android", ...
    fn platform(&self) -> &'static str;
    /// Other open windows or recent apps, one per line, for the model's context.
    fn other_windows(&mut self) -> String;
    /// Paths named by `file` predicates of the program about to run.
    fn watch_files(&mut self, files: Vec<String>);
    /// Effects delivered since the last call, one line each, for the log.
    fn drain_log(&mut self) -> Vec<String>;
    /// Platform-specific rules appended to the system prompt (empty on Linux, whose
    /// rules are the prompt's defaults).
    fn notes(&mut self) -> String {
        String::new()
    }
    /// True when `name` is exactly one installed app that is not open yet, so the runtime may
    /// open it before the planner is asked (see [`fastpath`]). The default never says yes.
    fn can_open(&mut self, _name: &str) -> bool {
        false
    }
    /// True when the file at `path` (as a `file` predicate names it) was created, written or moved
    /// there at or after `since`. The default cannot tell, and says no.
    fn changed_since(&mut self, _path: &str, _since: SystemTime) -> bool {
        false
    }

    /// The user's Stop for the run that starts: a platform whose single effects take long (a long
    /// text typed key by key) checks it on the way. The default leaves it to the step boundaries.
    fn set_cancel(&mut self, _cancel: Option<Arc<AtomicBool>>) {}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Several actions per model call (default).
    Segments,
    /// One action per model call: the safe fallback and the baseline.
    Step,
}

#[derive(Clone)]
pub struct Options {
    pub mode: Mode,
    pub max_turns: u32,
    pub view_limit: usize,
    pub verbose: bool,
    /// The user's Stop. Checked before every model call and every effect, so a run ends within one step.
    pub cancel: Option<Arc<AtomicBool>>,
    /// Run each step of a segment as soon as it is complete in the streamed reply.
    pub stream: bool,
    /// Show the maps of apps the task names, so one segment can open an app and go on.
    pub target_maps: bool,
    /// Open the model's and checkers' connections on a background thread when the run starts.
    pub prewarm: bool,
    /// After a segment whose goal held, ask the fast checker (Jev) whether the whole task is done,
    /// alongside the next planner call; if it is confident, end there instead of waiting for "done".
    pub early_check: bool,
    /// Open the app a task starts by naming before the first planner call (see [`fastpath`]).
    pub fast_open: bool,
}

impl Options {
    pub(crate) fn cancelled(&self) -> bool {
        self.cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed))
    }
}

/// The summary of a run the user stopped.
pub const STOPPED: &str = "stopped by the user";

impl Default for Options {
    fn default() -> Self {
        Self {
            mode: Mode::Segments,
            max_turns: 12,
            view_limit: 250,
            verbose: false,
            cancel: None,
            stream: true,
            target_maps: true,
            prewarm: true,
            early_check: true,
            fast_open: true,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Turn {
    pub note: String,
    pub result: String,
    pub model_ms: u64,
    pub run_ms: u64,
    pub actions: Vec<String>,
}

/// How a run ended, so a front end can show and say the right thing without reading `summary`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum End {
    /// The task is done and a check confirmed it (the only end with `ok` true).
    Done,
    /// The planner said done, but no checker could confirm it. The task may well be complete.
    Unverified,
    /// The user did not approve a risky step (or nobody could be asked).
    Refused,
    /// The user pressed Stop.
    Stopped,
    /// The planner answered `fail`: impossible, unsafe, or it needs something from the user.
    GaveUp,
    /// Three segments in a row were invalid or failed.
    Failed,
    /// The model could not be reached or answered with an error.
    ModelError,
    /// The turn limit was reached.
    OutOfTurns,
}

#[derive(Debug, Clone, Serialize)]
pub struct Outcome {
    pub ok: bool,
    /// Why the run ended; `ok` is true only for [`End::Done`].
    pub end: End,
    /// For logs and reports. Show [`Outcome::user_text`] and speak [`Outcome::spoken_text`] instead:
    /// they are the only words meant for the person.
    pub summary: String,
    /// The request and its answer together are about a secret ("What's my PIN?", "It's 4821."), so
    /// the answer is shown and not read out.
    pub private: bool,
    pub verdict: Option<Verdict>,
    pub turns: Vec<Turn>,
    pub model_calls: u32,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub ms: u64,
    /// Wall time of each planner call, in order (also the ones that answered done or were unusable).
    pub model_calls_ms: Vec<u64>,
    /// Time to the first reply text of each streamed planner call, in order.
    pub model_first_text_ms: Vec<u64>,
    /// Where the time went, in milliseconds.
    pub timing: Timing,
}

/// Wall time per phase. `harness_ms` is everything that is not a model or checker call.
#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct Timing {
    pub observe_ms: u64,
    pub model_ms: u64,
    pub run_ms: u64,
    pub check_ms: u64,
    pub harness_ms: u64,
    /// From the start of the run to the sending of the first effect that was delivered (0: none).
    pub first_action_ms: u64,
}

thread_local! {
    static TIMING: std::cell::Cell<Timing> = const { std::cell::Cell::new(Timing { observe_ms: 0, model_ms: 0, run_ms: 0, check_ms: 0, harness_ms: 0, first_action_ms: 0 }) };
}

fn add_time(f: impl FnOnce(&mut Timing)) {
    TIMING.with(|c| {
        let mut t = c.get();
        f(&mut t);
        c.set(t);
    });
}

fn observe<P: Platform + ?Sized>(p: &mut P, limit: usize) -> (String, Option<String>) {
    let t = Instant::now();
    let out = observe_inner(p, limit);
    let ms = t.elapsed().as_millis() as u64;
    add_time(|x| x.observe_ms += ms);
    out
}

fn observe_inner<P: Platform + ?Sized>(p: &mut P, limit: usize) -> (String, Option<String>) {
    p.refresh();
    let ui = p.snapshot();
    let app = ui.app.clone();
    let mut text = view::render(ui, limit);
    let others = p.other_windows();
    if !others.trim().is_empty() {
        text.push_str("\nOTHER WINDOWS:\n");
        text.push_str(&others);
    }
    (text, app)
}

/// Run a task to the end. `log` receives one human-readable line per event.
pub fn run_task<P: Platform + ?Sized>(
    platform: &mut P,
    model: &dyn Model,
    decider: &mut dyn Decider,
    approver: &mut dyn Approver,
    task: &str,
    opts: &Options,
    log: &mut dyn FnMut(&str),
) -> Outcome {
    // One platform may serve many tasks: what an earlier one left in the log is not this one's.
    let _ = platform.drain_log();
    let mut out = run_loop(platform, model, decider, approver, task, opts, log);
    // Stop wins over any verdict or limit that was reached while the user pressed it.
    if opts.cancelled() && out.end != End::Stopped {
        log(STOPPED);
        out.ok = false;
        out.end = End::Stopped;
        out.summary = STOPPED.into();
    }
    out
}

/// The effects delivered since the last call, also written to the log.
fn delivered<P: Platform + ?Sized>(platform: &mut P, log: &mut dyn FnMut(&str)) -> Vec<String> {
    let actions = platform.drain_log();
    for a in &actions {
        log(&format!("  {a}"));
    }
    actions
}

/// Does the first line of `task` ask for an answer rather than an action? Then only the planner's
/// `done` text can finish it, so a check of the screen alone must not end the run.
fn is_question(task: &str) -> bool {
    let line = task.trim().lines().next().unwrap_or("").to_lowercase();
    let first = line
        .split(|c: char| !c.is_alphanumeric())
        .next()
        .unwrap_or_default();
    const ASKS: [&str; 15] = [
        "what", "when", "where", "who", "whose", "which", "how", "why", "is", "are", "was", "were", "does",
        "did", "has",
    ];
    // "Can you open Settings?" is a request.
    const REQUESTS: [&str; 5] = ["can", "could", "would", "will", "please"];
    ASKS.contains(&first)
        || line.starts_with("tell me ")
        || line.trim_end().ends_with('?') && !REQUESTS.contains(&first)
}

/// What the checker gets: the task, the steps so far, and `last` (what is claimed now).
fn evidence(task: &str, history: &[String], last: &str) -> String {
    let steps = if history.is_empty() {
        "(none)".into()
    } else {
        history.join("\n")
    };
    format!(
        "{task}\n\nSTEPS THE AGENT RAN (each checked by the runtime on a fresh read of the screen):\n{steps}\n\n{last}"
    )
}

/// The most effects one run of `steps` can deliver.
fn most_effects(steps: &[crate::Step]) -> u32 {
    use crate::Step;
    steps
        .iter()
        .map(|s| match s {
            Step::Assert(_) | Step::WaitUntil { .. } => 0,
            Step::If { then, otherwise, .. } => most_effects(then).max(most_effects(otherwise)),
            Step::While { body, max, .. } => most_effects(body).saturating_mul(*max),
            _ => 1,
        })
        .fold(0, u32::saturating_add)
}

/// Is there a `shell` step in `steps`, at any depth?
fn runs_shell(steps: &[crate::Step]) -> bool {
    use crate::Step;
    steps.iter().any(|s| match s {
        Step::Shell(_) => true,
        Step::If { then, otherwise, .. } => runs_shell(then) || runs_shell(otherwise),
        Step::While { body, .. } => runs_shell(body),
        _ => false,
    })
}

/// The source of the "program" field, as the planner wrote it, so that the strict parser still
/// sees a field given twice.
fn program_source(reply: &str) -> Result<String, String> {
    #[derive(serde::Deserialize)]
    struct Envelope<'a> {
        #[serde(borrow, default)]
        program: Option<&'a serde_json::value::RawValue>,
    }
    let object = model::json_object(reply).ok_or("the reply is not a JSON object")?;
    let envelope: Envelope = serde_json::from_str(object).map_err(|e| e.to_string())?;
    envelope
        .program
        .map(|p| p.get().to_string())
        .ok_or_else(|| "the reply has no program".into())
}

fn run_loop<P: Platform + ?Sized>(
    platform: &mut P,
    model: &dyn Model,
    decider: &mut dyn Decider,
    approver: &mut dyn Approver,
    task: &str,
    opts: &Options,
    log: &mut dyn FnMut(&str),
) -> Outcome {
    let start = Instant::now();
    // File times come from a coarser clock, a few milliseconds behind.
    let started = SystemTime::now() - Duration::from_millis(20);
    TIMING.with(|c| c.set(Timing::default()));
    platform.set_cancel(opts.cancel.clone());
    if opts.prewarm {
        prewarm(model, decider);
    }
    let mut system = prompt::SYSTEM.to_string();
    if opts.mode == Mode::Step {
        system.push_str(prompt::STEP_MODE);
    }
    let notes = platform.notes();
    if !notes.trim().is_empty() {
        system.push('\n');
        system.push_str(&notes);
    }
    let mut history: Vec<String> = Vec::new();
    let mut turns = Vec::new();
    let (mut calls, mut tin, mut tout) = (0u32, 0u64, 0u64);
    let mut failures_in_a_row = 0;
    // The view and steps of the last segment that ran, to notice a plan that goes in circles.
    let mut last_plan: Option<(String, Vec<crate::Step>)> = None;
    // Evidence for an early "is it done?" after a segment that held but did not claim to finish.
    let mut ask_early: Option<String> = None;
    // Texts typed (and delivered) by the last segment, when that segment then failed.
    let mut typed_before_failure: Vec<String> = Vec::new();
    let call_ms: RefCell<Vec<u64>> = RefCell::new(Vec::new());
    let first_text: RefCell<Vec<u64>> = RefCell::new(Vec::new());
    let first_action: std::cell::Cell<Option<Instant>> = std::cell::Cell::new(None);
    let first_action_ms = |at: Option<Instant>| at.map_or(0, |a| a.duration_since(start).as_millis() as u64);
    let finish =
        |end: End, summary: String, verdict: Option<Verdict>, turns: Vec<Turn>, calls, tin, tout| Outcome {
            ok: end == End::Done,
            end,
            private: confidential::holds_secret(&format!("{task} {summary}")),
            summary,
            verdict,
            turns,
            model_calls: calls,
            input_tokens: tin,
            output_tokens: tout,
            ms: start.elapsed().as_millis() as u64,
            model_calls_ms: call_ms.borrow().clone(),
            model_first_text_ms: first_text.borrow().clone(),
            timing: {
                let mut t = TIMING.with(|c| c.get());
                t.first_action_ms = first_action_ms(first_action.get());
                let total = start.elapsed().as_millis() as u64;
                t.harness_ms = total.saturating_sub(t.model_ms + t.check_ms);
                t
            },
        };

    // The fast path: a task that starts with "open <an installed app>" gets the app at once.
    if opts.fast_open
        && opts.mode == Mode::Segments
        && !opts.cancelled()
        && let Some((app, whole)) = fast_open_target(platform, task, opts)
    {
        let note = format!("Open {app}");
        log(&format!("segment 0: {note} (0 ms model, fast path)"));
        log(&format!("status: Opening {app}"));
        let mut live = segment::Live::new(false);
        let run_start = Instant::now();
        let result = live.run(
            platform,
            approver,
            opts,
            vec![crate::Step::Open(app.clone())],
            0,
            false,
        );
        first_action.set(live.first_effect);
        let run_ms = run_start.elapsed().as_millis() as u64;
        add_time(|x| x.run_ms += run_ms);
        let actions = delivered(platform, log);
        let ok = result.is_ok() && live.refused.is_empty();
        let result_text = if ok {
            "ok: the app was opened".to_string()
        } else {
            "FAILED: the app did not open".to_string()
        };
        log(&format!("  -> {result_text} ({run_ms} ms)"));
        history.push(format!(
            "turn 0 (done by the runtime before your first reply): {note} [{}] -> {result_text}{}",
            actions.join("; "),
            if ok {
                ". Do not open it again; continue from the VIEW."
            } else {
                ""
            }
        ));
        turns.push(Turn {
            note,
            result: result_text,
            model_ms: 0,
            run_ms,
            actions,
        });
        if ok && whole {
            // Nothing else was asked: the checker alone can say the task is done.
            let (v, _) = verify(platform, decider, &evidence(task, &history, ""), None, opts, log);
            if v == Verdict::Confirmed {
                return finish(End::Done, String::new(), Some(v), turns, calls, tin, tout);
            }
        }
    }
    for turn in 0..opts.max_turns {
        if opts.cancelled() {
            log(STOPPED);
            return finish(End::Stopped, STOPPED.into(), None, turns, calls, tin, tout);
        }
        let (view_text, app) = observe(platform, opts.view_limit);
        let map = app
            .as_deref()
            .and_then(|a| maps::for_app(a, platform.platform()))
            .unwrap_or_default();
        let hist = if history.is_empty() {
            "(none yet)".to_string()
        } else {
            history.join("\n")
        };
        // Maps of the apps the task names, so a segment can open one and keep going.
        let targets = if opts.target_maps {
            maps::for_task(task, platform.platform(), app.as_deref())
        } else {
            Vec::new()
        };
        let targets = if targets.is_empty() {
            String::new()
        } else {
            let lines: Vec<String> = targets.iter().map(|(n, m)| format!("- {n}: {m}")).collect();
            format!("\n\nTARGET APP MAPS (apps the task names):\n{}", lines.join("\n"))
        };
        let user = format!(
            // Stable parts first (task, app map), changing parts last, so prefix caches hit more.
            "TASK: {task}\n\nAPP MAP ({}):\n{}{targets}\n\nHISTORY:\n{hist}\n\nVIEW:\n{view_text}",
            app.as_deref().unwrap_or("unknown app"),
            if map.is_empty() { "(none)" } else { &map }
        );
        if opts.verbose {
            log(&format!("--- turn {} view ---\n{view_text}", turn + 1));
        }
        log(if turn == 0 && turns.is_empty() {
            "status: Thinking"
        } else {
            "status: Planning the next step"
        });
        // Reading the screen takes time, and so may the front end's status line.
        if opts.cancelled() {
            log(STOPPED);
            return finish(End::Stopped, STOPPED.into(), None, turns, calls, tin, tout);
        }
        // Steps run as soon as they are complete in the streamed reply (segment mode only).
        let mut live = segment::Live::new(opts.stream && opts.mode == Mode::Segments);
        live.no_retype = std::mem::take(&mut typed_before_failure);
        live.turn = turn + 1;
        live.gate = ask_early
            .take()
            .and_then(|evidence| decider.early(&evidence, &view_text));
        // Timed here, not by the model client: some run the call on a thread of their own, and
        // their time does not include the steps. What runs in the callback is not model time.
        let (called, mut in_steps) = (Instant::now(), Duration::ZERO);
        let streamed = model.stream(
            &system,
            &[Msg {
                user: true,
                text: user,
            }],
            &mut |chunk| {
                let t = Instant::now();
                let go_on = live.feed(chunk, &mut *platform, &mut *approver, opts, &mut *log);
                in_steps += t.elapsed();
                go_on
            },
        );
        let model_ms = called.elapsed().saturating_sub(in_steps).as_millis() as u64;
        add_time(|x| x.model_ms += model_ms);
        call_ms.borrow_mut().push(model_ms);
        calls += 1;
        if first_action.get().is_none() {
            first_action.set(live.first_effect);
        }
        let reply = match streamed {
            _ if opts.cancelled() => {
                // Steps that ran before the Stop belong to this run, not to the next one.
                let actions = delivered(platform, log);
                if !actions.is_empty() {
                    add_time(|x| x.run_ms += live.run_ms);
                    turns.push(Turn {
                        note: segment::partial_note(live.text()).unwrap_or_default(),
                        result: STOPPED.into(),
                        model_ms,
                        run_ms: live.run_ms,
                        actions,
                    });
                }
                log(STOPPED);
                return finish(End::Stopped, STOPPED.into(), None, turns, calls, tin, tout);
            }
            Ok(r) => r,
            Err(e) if live.ran.is_empty() && live.stop.is_none() => {
                // The segment before may have finished the task: that check does not need the planner.
                if live.gate_confirms() {
                    add_time(|x| x.check_ms += live.gate_ms);
                    log(&format!(
                        "check (early, {}): Confirmed after the last segment ({} ms waited); the next planner call failed: {e:#}",
                        decider.name(),
                        live.gate_ms
                    ));
                    return finish(
                        End::Done,
                        String::new(),
                        Some(Verdict::Confirmed),
                        turns,
                        calls,
                        tin,
                        tout,
                    );
                }
                return finish(
                    End::ModelError,
                    format!("model error: {e:#}"),
                    None,
                    turns,
                    calls,
                    tin,
                    tout,
                );
            }
            // Steps already ran: report the broken stream like a failed segment and look again.
            Err(e) => {
                live.stop.get_or_insert(segment::Stop::Failed(serde_json::json!({
                    "reason": format!("the reply stream broke after {} steps ran: {e:#}", live.ran.len())
                })));
                model::Reply {
                    text: live.text().to_string(),
                    ..model::Reply::default()
                }
            }
        };
        if let Some(ft) = reply.first_text_ms {
            first_text.borrow_mut().push(ft);
        }
        tin = tin.saturating_add(reply.input_tokens);
        tout = tout.saturating_add(reply.output_tokens);
        let streamed_steps = live.ran.len();
        if opts.verbose {
            log(&format!("--- turn {} reply ---\n{}", turn + 1, reply.text.trim()));
        }
        let answer = extract_json(&reply.text);
        // The early check is due before anything of this reply runs, including a "done".
        let wants_gate = live.gate.is_some()
            && answer
                .as_ref()
                .is_none_or(|a| a["done"].is_string() || a["program"].is_object());
        if wants_gate || live.early_done {
            let confirmed = live.early_done || live.gate_confirms();
            if confirmed {
                add_time(|x| x.check_ms += live.gate_ms);
                // A "done" reply carries the answer the user asked for; keep it. Without one, the
                // last note is the planner's instruction for its next step ("Navigate to ..."),
                // not something to say to the user: leave it empty so the user hears "Done.".
                let summary = answer
                    .as_ref()
                    .and_then(|a| a["done"].as_str())
                    .map(|done| said(done, log))
                    .unwrap_or_default();
                log(&format!(
                    "check (early, {}): Confirmed after the last segment ({} ms waited); {}",
                    decider.name(),
                    live.gate_ms,
                    if answer.as_ref().is_some_and(|a| a["done"].is_string()) {
                        "the planner's done stands without a second check"
                    } else {
                        "nothing of the planner's next reply ran"
                    }
                ));
                return finish(
                    End::Done,
                    summary,
                    Some(Verdict::Confirmed),
                    turns,
                    calls,
                    tin,
                    tout,
                );
            }
        } else if live.gate.is_some() {
            log("early check not used (the reply had no program)");
        }
        if let Some(v) = live.gate_verdict
            && !live.early_done
        {
            add_time(|x| x.check_ms += live.gate_ms);
            log(&format!(
                "check (early, {}): {v:?}, so the planner's reply is used ({} ms waited)",
                decider.name(),
                live.gate_ms
            ));
        }
        if live.stop.is_none() && live.refused.is_empty() && streamed_steps == 0 {
            let Some(answer) = answer.as_ref() else {
                let why = if reply.truncated {
                    "your reply hit the token limit before its first step was complete; answer with one much shorter JSON object"
                } else {
                    "your reply was not a JSON object; answer with exactly one JSON object"
                };
                history.push(format!("turn {}: {why}", turn + 1));
                log("model reply was not JSON; asking again");
                // Nothing ran, so the text typed before still must not be typed again unasked.
                typed_before_failure = std::mem::take(&mut live.no_retype);
                failures_in_a_row += 1;
                if failures_in_a_row >= 3 {
                    let why = "three unusable replies or failed segments in a row".into();
                    return finish(End::Failed, why, None, turns, calls, tin, tout);
                }
                continue;
            };
            if let Some(done) = answer["done"].as_str() {
                log(&format!("model says done: {done} ({model_ms} ms model)"));
                // The checker sees what the planner saw: the steps, for what the screen no longer
                // shows, and the answer, which may be nowhere on the screen.
                let claim = format!("{}\n{done}", prompt::ANSWER);
                let (v, why) = verify(
                    platform,
                    decider,
                    &evidence(task, &history, &claim),
                    // On a phone the first read may show the status bar (battery, time) and the
                    // next one, with the app settled, no longer.
                    is_question(task).then_some(view_text.as_str()),
                    opts,
                    log,
                );
                if v == Verdict::Contradicted {
                    typed_before_failure = std::mem::take(&mut live.no_retype);
                    history.push(format!(
                        "turn {}: you said done, but the checker disagrees: {why}. Look again.",
                        turn + 1
                    ));
                    continue;
                }
                return finish(
                    if v == Verdict::Confirmed {
                        End::Done
                    } else {
                        End::Unverified
                    },
                    said(done, log),
                    Some(v),
                    turns,
                    calls,
                    tin,
                    tout,
                );
            }
            if let Some(why) = answer["fail"].as_str() {
                log(&format!("model gives up: {why}"));
                return finish(End::GaveUp, why.to_string(), None, turns, calls, tin, tout);
            }
        }
        let answer = answer.unwrap_or_default();
        let note = answer["note"]
            .as_str()
            .map(String::from)
            .or_else(|| segment::partial_note(&reply.text))
            .unwrap_or_default();
        let finishes = answer["finishes_task"].as_bool().unwrap_or(false);
        let ran_note = if streamed_steps > 0 {
            format!(" after {streamed_steps} steps already ran")
        } else {
            String::new()
        };
        // The whole program, once the reply is complete. Steps that ran must be its first steps.
        let program = match &live.stop {
            Some(segment::Stop::Invalid(e)) => Err(e.clone()),
            Some(segment::Stop::Failed(_)) => Ok(None),
            None if !live.refused.is_empty() => Ok(None),
            None => match program_source(&reply.text).and_then(|src| Program::parse(&src)) {
                Ok(p) if p.steps().get(..streamed_steps) == Some(&live.ran[..]) => {
                    match live.retyped(&p.steps()[streamed_steps..]) {
                        Some(why) => Err(why),
                        None => Ok(Some(p)),
                    }
                }
                Ok(_) => Err("the finished reply does not match the steps that ran".into()),
                Err(e) if reply.truncated => Err(format!("{e} (the reply hit the token limit)")),
                Err(e) => Err(e),
            },
        };
        let program = match program {
            Ok(p) => p,
            Err(e) => {
                log(&format!("invalid program{ran_note}: {e}"));
                // Steps that ran while the reply streamed took effect. Name them, or the
                // planner repeats them (a second window of the app, the text typed twice).
                let ran = delivered(platform, log);
                add_time(|x| x.run_ms += live.run_ms);
                if !ran.is_empty() {
                    turns.push(Turn {
                        note: note.clone(),
                        result: format!("FAILED: invalid program{ran_note}: {e}"),
                        model_ms,
                        run_ms: live.run_ms,
                        actions: ran.clone(),
                    });
                }
                // The next reply must not type again what was typed now, or, when nothing ran,
                // what was typed before. A repeat that was just refused may be sent once more.
                typed_before_failure = std::mem::take(&mut live.typed);
                if ran.is_empty() && !live.retype_blocked {
                    typed_before_failure = std::mem::take(&mut live.no_retype);
                }
                let ran = if ran.is_empty() {
                    String::new()
                } else {
                    let did: Vec<String> = ran.iter().map(|a| a.chars().take(100).collect()).collect();
                    format!(
                        " These steps ALREADY RAN and took effect, do not repeat them: [{}]. Continue from the new VIEW.",
                        did.join("; ")
                    )
                };
                history.push(format!(
                    "turn {}: your program was invalid{ran_note} ({e}); fix it.{ran}",
                    turn + 1
                ));
                // A refused repeat of typed text is a question back to the planner, not a failure.
                if !live.retype_blocked {
                    failures_in_a_row += 1;
                }
                if failures_in_a_row >= 3 {
                    return finish(
                        End::Failed,
                        "three invalid or failed segments in a row".into(),
                        None,
                        turns,
                        calls,
                        tin,
                        tout,
                    );
                }
                continue;
            }
        };
        if let Some(program) = &program
            && opts.mode == Mode::Step
        {
            let effects = most_effects(program.steps());
            if effects > 1 {
                history.push(format!(
                    "turn {}: step mode allows one action per program, also inside if and while; yours could run {effects}",
                    turn + 1
                ));
                typed_before_failure = std::mem::take(&mut live.no_retype);
                failures_in_a_row += 1;
                if failures_in_a_row >= 3 {
                    let why = "three invalid or failed segments in a row".into();
                    return finish(End::Failed, why, None, turns, calls, tin, tout);
                }
                continue;
            }
        }
        log(&format!(
            "segment {}: {note} ({model_ms} ms model{})",
            turn + 1,
            reply
                .first_text_ms
                .map(|t| format!(", first text at {t} ms"))
                .unwrap_or_default()
        ));
        let run_start = Instant::now();
        let result = match (&live.stop, &program) {
            (Some(segment::Stop::Failed(f)), _) => Err(f.clone()),
            (_, Some(program)) if live.refused.is_empty() => {
                // What is left after the streamed steps: usually only the goal, on a fresh read.
                let rest = program.steps()[streamed_steps..].to_vec();
                if let Some(first) = rest.first().filter(|_| rest.len() > 1 || streamed_steps == 0) {
                    log(&format!("status: {}", segment::status_of(first)));
                }
                live.run(platform, approver, opts, rest, streamed_steps, true)
            }
            _ => Err(serde_json::json!({"reason": "denied"})),
        };
        if first_action.get().is_none() {
            first_action.set(live.first_effect);
        }
        let refused = std::mem::take(&mut live.refused);
        let actions = delivered(platform, log);
        let run_ms = run_start.elapsed().as_millis() as u64 + live.run_ms;
        add_time(|x| x.run_ms += run_ms);
        if streamed_steps > 0 {
            log(&format!(
                "  ({streamed_steps} steps ran while the reply streamed, {} ms)",
                live.run_ms
            ));
        }
        if result.is_err() {
            // The keys of a delivered `type` step cannot be taken back: remember them.
            typed_before_failure = std::mem::take(&mut live.typed);
        }
        let result_text = match &result {
            Ok(_) => "ok: steps ran and the goal held".to_string(),
            Err(f) if f["path"] == "/goal" && !actions.is_empty() => {
                let mut f = f.clone();
                if let Some(o) = f.as_object_mut() {
                    o.remove("stats");
                    o.remove("at_ms");
                }
                format!(
                    "GOAL FAILED, but every step ran and was delivered (do not repeat them; look at the VIEW and fix the goal): {f}"
                )
            }
            Err(f) => {
                let mut f = f.clone();
                if let Some(o) = f.as_object_mut() {
                    o.remove("stats");
                    o.remove("at_ms");
                }
                let unsure = if f["reason"]["dispatch"] == "indeterminate" {
                    " (nobody can tell whether this step took effect: look at the VIEW before you send it again)"
                } else {
                    ""
                };
                format!("FAILED: {f}{unsure}")
            }
        };
        log(&format!("  -> {result_text} ({run_ms} ms)"));
        turns.push(Turn {
            note: note.clone(),
            result: result_text.clone(),
            model_ms,
            run_ms,
            actions,
        });
        if opts.cancelled() {
            log(STOPPED);
            return finish(End::Stopped, STOPPED.into(), None, turns, calls, tin, tout);
        }
        if !refused.is_empty() {
            let what = refused.join(", ");
            log(&format!("stopped: the user did not approve {what}"));
            return finish(
                End::Refused,
                format!("stopped before a risky action the user did not approve: {what}"),
                None,
                turns,
                calls,
                tin,
                tout,
            );
        }
        // What was acted on, by name, so later turns and the checker know which
        // result was opened, not just that "a link" was clicked.
        let did: Vec<String> = turns
            .last()
            .map(|t| t.actions.iter().map(|a| a.chars().take(100).collect()).collect())
            .unwrap_or_default();
        let did = if did.is_empty() {
            String::new()
        } else {
            format!(" [{}]", did.join("; "))
        };
        history.push(format!("turn {}: {note}{did} -> {result_text}", turn + 1));
        // The same steps on the same screen as last turn: they changed nothing then, and will not now.
        let plan = program.as_ref().map(|p| (view_text.clone(), p.steps().to_vec()));
        let circling = result.is_ok()
            && plan.is_some()
            && plan == last_plan
            // Unless this time they did something.
            && observe(platform, opts.view_limit).0 == view_text;
        last_plan = plan;
        match result {
            Ok(_) => {
                if !finishes
                    && !circling
                    && opts.early_check
                    && opts.mode == Mode::Segments
                    && !is_question(task)
                {
                    let last = format!(
                        "The last step's goal held on a fresh read: {}",
                        answer["program"]["goal"]
                    );
                    ask_early = Some(evidence(task, &history, &last));
                }
                if finishes {
                    let last = format!(
                        "The final step's goal held on a fresh read: {}",
                        answer["program"]["goal"]
                    );
                    let evidence = evidence(task, &history, &last);
                    // A file that this run made or changed is proof the view cannot show; accept
                    // it. One that was there before says nothing about the task.
                    let files = crate::Predicate::parse(&answer["program"]["goal"].to_string())
                        .map(|goal| required_files(&goal))
                        .unwrap_or_default();
                    let has_file = !files.is_empty()
                        && !program.as_ref().is_some_and(|p| runs_shell(p.steps()))
                        && files.iter().all(|f| platform.changed_since(f, started));
                    if has_file {
                        log("check (runtime): file goal held on disk");
                        return finish(
                            End::Done,
                            String::new(),
                            Some(Verdict::Confirmed),
                            turns,
                            calls,
                            tin,
                            tout,
                        );
                    }
                    let (v, why) = verify(platform, decider, &evidence, None, opts, log);
                    match v {
                        // `note` is the planner's instruction for this segment, not words for the user.
                        Verdict::Confirmed => return finish(End::Done, String::new(), Some(v), turns, calls, tin, tout),
                        Verdict::Uncertain if decider.name() == "offline" => {
                            log("check (offline): the goal held; no independent checker");
                            return finish(End::Done, String::new(), Some(v), turns, calls, tin, tout)
                        }
                        _ => history.push(format!("turn {}: checker after the final segment: {why}. If the task is really complete answer done; otherwise continue.", turn + 1)),
                    }
                }
                if !circling {
                    failures_in_a_row = 0;
                    continue;
                }
                failures_in_a_row += 1;
                log("  no progress: the same steps ran on an unchanged screen");
                if failures_in_a_row >= 3 {
                    return finish(
                        End::Failed,
                        "no progress: the same steps on an unchanged screen, three times".into(),
                        None,
                        turns,
                        calls,
                        tin,
                        tout,
                    );
                }
                history.push(format!(
                    "turn {}: you sent the same program for the same VIEW as the turn before, and the screen did not change. Do something different, or answer done or fail.",
                    turn + 1
                ));
            }
            Err(_) => {
                // A segment that acted before it failed changed the screen: the planner has
                // something new to work from, so it is not a step towards giving up. Only
                // segments that achieved nothing count; the turn limit bounds the rest.
                if live.delivered > 0 {
                    failures_in_a_row = failures_in_a_row.min(1);
                } else if !live.retype_blocked {
                    // A refused repeat of typed text is a question back to the planner.
                    failures_in_a_row += 1;
                }
                if failures_in_a_row >= 3 {
                    return finish(
                        End::Failed,
                        "three failed segments in a row".into(),
                        None,
                        turns,
                        calls,
                        tin,
                        tout,
                    );
                }
            }
        }
    }
    finish(
        End::OutOfTurns,
        format!("not done after {} turns", opts.max_turns),
        None,
        turns,
        calls,
        tin,
        tout,
    )
}

/// The app the fast path may open for `task`, and whether opening it is the whole task.
///
/// One case is left to the planner: the task goes on after the app, and the app's TARGET APP
/// MAP offers a link that opens it at the right place (`tel:`, `smsto:`, `https://`). There one
/// reply opens the link and is done, and opening the app's first screen ahead of it would only
/// add a second launch to wait for.
fn fast_open_target<P: Platform + ?Sized>(
    platform: &mut P,
    task: &str,
    opts: &Options,
) -> Option<(String, bool)> {
    let opening = fastpath::opening(task)?;
    let app = opening
        .candidates
        .iter()
        .find(|c| opening.is_plain(c) && platform.can_open(c))?
        .clone();
    let whole = opening.is_whole_task(&app);
    let linked = opts.target_maps
        && maps::for_task(task, platform.platform(), None)
            .iter()
            .any(|(_, map)| fastpath::offers_link(map));
    (whole || !linked).then_some((app, whole))
}

/// The planner's `done` text as the run's summary: kept when it is an answer for the person,
/// dropped (with a log line) when it is an order or a plan, so nobody is told what to do next.
fn said(done: &str, log: &mut dyn FnMut(&str)) -> String {
    let answer = say::answer(done);
    if answer.is_empty() && !done.trim().is_empty() {
        log(&format!(
            "the planner's done text reads like a step, not an answer; not shown or said: {done:?}"
        ));
    }
    answer
}

/// The files that must exist for `goal` to hold: a `file` test, or the ones in an `all`.
/// A node that is merely named "file", or a file as one choice of an `any`, is no such proof.
fn required_files(goal: &crate::Predicate) -> Vec<String> {
    match goal {
        crate::Predicate::File(path) => vec![path.clone()],
        crate::Predicate::All(ps) => ps.iter().flat_map(required_files).collect(),
        _ => Vec::new(),
    }
}

/// Opens the connections of `model` and `decider` on a background thread and returns at once.
/// Voice front ends call this when the user starts speaking; `run_task` calls it at its start.
/// The checkers' hosts may be far away, and their check comes at the end of the run, when a
/// connection opened now is still in the pool.
pub fn prewarm(model: &dyn Model, decider: &dyn Decider) {
    let warmers: Vec<model::Warmer> = [model.warmer(), decider.warmer()].into_iter().flatten().collect();
    if warmers.is_empty() {
        return;
    }
    // A failed spawn only loses the head start.
    let _ = std::thread::Builder::new()
        .name("parachute-prewarm".into())
        .spawn(move || warmers.into_iter().for_each(|w| w()));
}

fn verify<P: Platform + ?Sized>(
    platform: &mut P,
    decider: &mut dyn Decider,
    task: &str,
    read_from: Option<&str>,
    opts: &Options,
    log: &mut dyn FnMut(&str),
) -> (Verdict, String) {
    if opts.cancelled() {
        return (Verdict::Uncertain, STOPPED.into());
    }
    log("status: Checking the result");
    let (view_text, _) = observe(platform, opts.view_limit);
    if opts.cancelled() {
        return (Verdict::Uncertain, STOPPED.into());
    }
    let t = Instant::now();
    let decided = match read_from.filter(|seen| *seen != view_text) {
        Some(seen) => decider.is_done(&format!("{task}\n\n{}\n{seen}", prompt::READ_FROM), &view_text),
        None => decider.is_done(task, &view_text),
    };
    let ms = t.elapsed().as_millis() as u64;
    add_time(|x| x.check_ms += ms);
    match decided {
        Ok(d) => {
            log(&format!(
                "check ({}): {:?}, {} ({} ms)",
                decider.name(),
                d.verdict,
                d.why,
                d.ms
            ));
            (d.verdict, d.why)
        }
        Err(e) => {
            log(&format!("check ({}) failed: {e:#}", decider.name()));
            (Verdict::Uncertain, format!("checker error: {e:#}"))
        }
    }
}

#[cfg(test)]
mod tests;
