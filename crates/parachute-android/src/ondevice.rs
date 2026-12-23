//! On-device mode: a whole task run inside the app, with the model settings the app
//! passes per task. There are no environment variables on Android.
//!
//! The same [`Transport`] that carries the device methods also carries two calls back
//! to the app: `progress {line}` for the live log and `approve {what}` for a risky step,
//! which blocks until the user has answered on screen.
use crate::{AndroidPlatform, CallError, Transport};
use parachute_core::agent::ask::{self, Consent, Next, Offer};
use parachute_core::agent::decider::{Chain, Decider, Jev, ModelDecider};
use parachute_core::agent::model::{Api, Fallback, HttpModel, Model, Msg, Reply, default_check_model};
use parachute_core::agent::plan::{self, PlanApprover, PlanDecision, PlanRequest};
use parachute_core::agent::policy::{About, Approver};
use parachute_core::agent::{self, Options};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::net::IpAddr;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

/// Model settings for one task, as the app's settings screen stores them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub api: Api,
    pub base_url: String,
    pub key: String,
    pub model: String,
    /// A faster model for the final "is it done?" check.
    pub check_model: Option<String>,
    /// TypeSafe Jev key; Jev is then the first done-checker.
    pub jev_key: Option<String>,
}

fn text(v: &Value, name: &str) -> Option<String> {
    v[name]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
}

impl Settings {
    /// Reads `{"api","base_url","key","model","check_model","jev_key"}`. The error names
    /// the setting that is missing or wrong and never contains a key.
    pub fn parse(v: &Value) -> Result<Self, String> {
        let api = match text(v, "api").as_deref() {
            Some("anthropic") | None => Api::Anthropic,
            Some("openai") => Api::OpenAi,
            Some(other) => return Err(format!("API kind must be anthropic or openai, not {other:?}")),
        };
        let base_url = text(v, "base_url").unwrap_or_else(|| {
            match api {
                Api::Anthropic => "https://api.anthropic.com",
                Api::OpenAi => "https://api.openai.com",
            }
            .into()
        });
        check_url(&base_url)?;
        Ok(Self {
            api,
            base_url,
            key: text(v, "key").ok_or("no API key: enter it in Settings")?,
            model: text(v, "model").ok_or("no model: enter it in Settings")?,
            check_model: text(v, "check_model"),
            jev_key: text(v, "jev_key"),
        })
    }
}

/// The host part of an http(s) URL, without port, brackets or user info.
fn host_of(url: &str) -> Option<(&str, &str)> {
    let (scheme, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.contains('@') {
        return None;
    }
    let host = match authority.strip_prefix('[') {
        Some(v6) => v6.split_once(']')?.0,
        None => authority.rsplit_once(':').map_or(authority, |(h, _)| h),
    };
    (!host.is_empty()).then_some((scheme, host))
}

/// Plain http is for the user's own network only: this phone, a LAN or a tailnet. Anything public needs https.
pub fn cleartext_allowed(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    if let Ok(ip) = host.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(a) => {
                let o = a.octets();
                a.is_private()
                    || a.is_loopback()
                    || a.is_link_local()
                    || (o[0] == 100 && (64..128).contains(&o[1]))
            }
            IpAddr::V6(a) => {
                let first = a.segments()[0];
                a.is_loopback() || first & 0xfe00 == 0xfc00 || first & 0xffc0 == 0xfe80
            }
        };
    }
    host == "localhost"
        || !host.contains('.')
        || [".local", ".lan", ".internal", ".home.arpa", ".ts.net"]
            .iter()
            .any(|s| host.ends_with(s))
}

/// Accepts https anywhere and http only where [`cleartext_allowed`] holds.
pub fn check_url(url: &str) -> Result<(), String> {
    match host_of(url) {
        Some(("https", _)) => Ok(()),
        Some(("http", host)) if cleartext_allowed(host) => Ok(()),
        Some(("http", host)) => Err(format!(
            "plain http is only allowed for hosts on your own network; use https for {host}"
        )),
        _ => Err("the base URL must look like https://host or http://lan-host:port".into()),
    }
}

/// One transport shared by the platform, the log and the approver. The agent loop is single-threaded,
/// so the borrows never overlap.
pub struct Shared<T>(Rc<RefCell<T>>);

impl<T> Shared<T> {
    pub fn new(transport: T) -> Self {
        Self(Rc::new(RefCell::new(transport)))
    }
}

impl<T> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Self(Rc::clone(&self.0))
    }
}

impl<T: Transport> Transport for Shared<T> {
    fn call(&mut self, method: &str, args: Value) -> Result<Value, CallError> {
        self.0.borrow_mut().call(method, args)
    }
}

/// Asks the user in the app. No answer, a lost call or a stopped run all mean no.
struct AskUser<T> {
    transport: Shared<T>,
    cancel: Arc<AtomicBool>,
}

impl<T: Transport> Approver for AskUser<T> {
    fn approve(&mut self, what: &str) -> bool {
        self.approve_about(what, &About::default())
    }

    fn approve_about(&mut self, what: &str, about: &About) -> bool {
        if self.cancel.load(Ordering::Relaxed) {
            return false;
        }
        self.transport
            .call("approve", json!({"what": what, "payment": about.payment}))
            .is_ok_and(|v| v["approved"].as_bool() == Some(true))
            && !self.cancel.load(Ordering::Relaxed)
    }
}

/// Puts the plan to the user in the app (host method `plan`). The app answers
/// `{"answer":"approve"}`, `{"answer":"reject"}` or `{"said":"the user's words"}`;
/// no answer, a lost call or a stopped run all mean no.
struct AskPlan<T> {
    transport: Shared<T>,
    cancel: Arc<AtomicBool>,
}

impl<T: Transport> PlanApprover for AskPlan<T> {
    fn review(&mut self, request: &PlanRequest) -> PlanDecision {
        if self.cancel.load(Ordering::Relaxed) {
            return PlanDecision::Reject;
        }
        let args = json!({"summary": request.plan, "say": agent::say::plan_aloud(request.plan), "question": plan::QUESTION, "round": request.round});
        let Ok(reply) = self.transport.call("plan", args) else {
            return PlanDecision::Reject;
        };
        if self.cancel.load(Ordering::Relaxed) {
            return PlanDecision::Reject;
        }
        match (reply["answer"].as_str(), reply["said"].as_str()) {
            (Some("approve"), _) => PlanDecision::Approve,
            // "Stop, not that one" is a stop, not a change to the plan.
            (None, Some(said)) if parachute_voice::utterance::stops_work(said, true) => PlanDecision::Reject,
            (None, Some(said)) => plan::interpret(said),
            _ => PlanDecision::Reject,
        }
    }
}

/// A model whose call returns as soon as the run is stopped. The HTTP request itself cannot be
/// interrupted, so it finishes on its own thread and its answer is dropped.
pub struct Interruptible {
    pub inner: Arc<dyn Model + Send + Sync>,
    pub cancel: Arc<AtomicBool>,
}

impl Model for Interruptible {
    fn name(&self) -> String {
        self.inner.name()
    }

    fn warmer(&self) -> Option<parachute_core::agent::model::Warmer> {
        self.inner.warmer()
    }

    fn complete(&self, system: &str, messages: &[Msg]) -> anyhow::Result<Reply> {
        let (tx, rx) = mpsc::channel();
        let (inner, system, messages) = (Arc::clone(&self.inner), system.to_string(), messages.to_vec());
        std::thread::Builder::new()
            .name("parachute-model".into())
            .spawn(move || {
                // The receiver is gone after a stop; nothing to do with the answer then.
                let _ = tx.send(inner.complete(&system, &messages));
            })?;
        loop {
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(reply) => return reply,
                Err(mpsc::RecvTimeoutError::Timeout) if self.cancel.load(Ordering::Relaxed) => {
                    anyhow::bail!("{}", agent::STOPPED)
                }
                Err(mpsc::RecvTimeoutError::Timeout) => (),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    anyhow::bail!("the model call ended without an answer")
                }
            }
        }
    }

    /// Streams on the worker thread and hands each piece of text to `on_text` on this thread, so
    /// steps still run here (next to the device) and Stop still ends the wait at once.
    fn stream(
        &self,
        system: &str,
        messages: &[Msg],
        on_text: &mut dyn FnMut(&str) -> bool,
    ) -> anyhow::Result<Reply> {
        enum Piece {
            Text(String),
            End(anyhow::Result<Reply>),
        }
        let start = std::time::Instant::now();
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (inner, system, messages, worker_stop) = (
            Arc::clone(&self.inner),
            system.to_string(),
            messages.to_vec(),
            Arc::clone(&stop),
        );
        std::thread::Builder::new()
            .name("parachute-model".into())
            .spawn(move || {
                let text_tx = tx.clone();
                let r = inner.stream(&system, &messages, &mut |t| {
                    text_tx.send(Piece::Text(t.to_string())).is_ok() && !worker_stop.load(Ordering::Relaxed)
                });
                let _ = tx.send(Piece::End(r));
            })?;
        let mut so_far = Reply::default();
        loop {
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(Piece::Text(t)) => {
                    so_far
                        .first_text_ms
                        .get_or_insert(start.elapsed().as_millis() as u64);
                    so_far.text.push_str(&t);
                    if !on_text(&t) {
                        // Leave the rest of the reply to the worker; it stops at its next piece.
                        stop.store(true, Ordering::Relaxed);
                        so_far.ms = start.elapsed().as_millis() as u64;
                        return Ok(so_far);
                    }
                }
                Ok(Piece::End(reply)) => {
                    let mut reply = reply?;
                    // The text already went to `on_text` piece by piece; keep the local timing.
                    reply.ms = start.elapsed().as_millis() as u64;
                    return Ok(reply);
                }
                Err(mpsc::RecvTimeoutError::Timeout) if self.cancel.load(Ordering::Relaxed) => {
                    stop.store(true, Ordering::Relaxed);
                    anyhow::bail!("{}", agent::STOPPED)
                }
                Err(mpsc::RecvTimeoutError::Timeout) => (),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    anyhow::bail!("the model call ended without an answer")
                }
            }
        }
    }
}

/// Runs the shared agent loop on the phone with the given model and checker.
/// With `plan_always`, and for a request that says "plan first", the plan is put to the
/// user before anything is done. Returns `{"ok":true,"user_text":"...","spoken_text":"...","outcome":{...}}`, or `{"ok":false,"error":"..."}` when the run could not start.
pub fn run<T: Transport>(
    transport: T,
    task: &str,
    model: &dyn Model,
    decider: &mut dyn Decider,
    opts: &Options,
    plan_always: bool,
) -> Value {
    let shared = Shared::new(transport);
    let mut platform = AndroidPlatform::new(shared.clone());
    if let Some(e) = &platform.read_error {
        return json!({"ok": false, "error": e});
    }
    let mut approver = AskUser {
        transport: shared.clone(),
        cancel: opts.cancel.clone().unwrap_or_default(),
    };
    let mut ask_plan = AskPlan {
        transport: shared.clone(),
        cancel: opts.cancel.clone().unwrap_or_default(),
    };
    let mut progress = shared;
    let (mut outcome, report) = plan::run_task_checked(
        &mut platform,
        model,
        decider,
        &mut approver,
        Some(plan::PlanCheck {
            approver: &mut ask_plan,
            always: plan_always,
            model: None,
        }),
        task,
        opts,
        &mut |line| {
            // The log is best effort; a lost line must not end the run.
            let _ = progress.call("progress", json!({"line": line}));
        },
    );
    // A plan the user turned down is not a failure to report in the log's words.
    if report.is_some_and(|r| !r.approved && r.why.as_deref() == Some("the plan was not approved")) {
        outcome.summary = CANCELLED.into();
    }
    // The app shows and speaks these two and nothing else of the outcome.
    json!({
        "ok": true,
        "user_text": outcome.user_text(),
        "spoken_text": outcome.spoken_text(),
        // What the user can say next: "Want me to try again?".
        "offer": outcome.offer().map(|o| json!({"kind": o.name(), "question": o.question()})),
        "outcome": outcome,
    })
}

/// What a run says when the user said no to its plan.
pub use agent::say::CANCELLED;

fn http(s: &Settings, model: &str, cancel: &Arc<AtomicBool>) -> Interruptible {
    Interruptible {
        inner: Arc::new(HttpModel::new(s.api, &s.base_url, &s.key, model)),
        cancel: Arc::clone(cancel),
    }
}

/// `{"op":"task","task":"...","settings":{...},"max_turns":12}`: builds the model clients from the
/// settings and runs the task to the end, or until `cancel` is set.
pub fn run_task<T: Transport>(transport: T, request: &Value, cancel: Arc<AtomicBool>) -> Value {
    let settings = match Settings::parse(&request["settings"]) {
        Ok(s) => s,
        Err(e) => return json!({"ok": false, "error": e}),
    };
    let Some(task) = text(request, "task") else {
        return json!({"ok": false, "error": "no task"});
    };
    let model = http(&settings, &settings.model, &cancel);
    // Without a checker model in the settings, use a known fast one on the same endpoint,
    // falling back to the planner if the endpoint does not serve it.
    let check_model = match settings.check_model.as_deref() {
        Some(m) => Some(http(&settings, m, &cancel)),
        None => default_check_model(&settings.base_url, &settings.model).map(|fast| {
            let client =
                |m: &str| Box::new(HttpModel::new(settings.api, &settings.base_url, &settings.key, m));
            Interruptible {
                inner: Arc::new(Fallback::new(client(fast), client(&settings.model))),
                cancel: Arc::clone(&cancel),
            }
        }),
    };
    let mut jev = settings.jev_key.as_ref().map(|key| Jev {
        key: key.clone(),
        model: "jev-latest".into(),
    });
    let mut model_decider = ModelDecider {
        model: check_model.as_ref().map_or(&model as &dyn Model, |m| m),
    };
    let mut deciders: Vec<&mut dyn Decider> = Vec::new();
    if let Some(j) = jev.as_mut() {
        deciders.push(j);
    }
    deciders.push(&mut model_decider);
    let mut chain = Chain { deciders };
    let opts = Options {
        max_turns: request["max_turns"]
            .as_u64()
            .map_or(12, |n| n.clamp(1, 40) as u32),
        cancel: Some(cancel),
        // Debug builds can turn streamed steps off to compare timings.
        stream: request["stream"].as_bool().unwrap_or(true),
        ..Options::default()
    };
    let plan_always = request["settings"]["plan_check"].as_bool() == Some(true);
    run(transport, &task, &model, &mut chain, &opts, plan_always)
}

/// `{"op":"prewarm","settings":{...}}`: opens the connections the next task will use (model,
/// checker model, Jev) and returns when they are open. The app calls it on a worker thread when
/// the user starts speaking; the connections wait in the shared pool for the task.
pub fn prewarm(request: &Value) -> Value {
    let settings = match Settings::parse(&request["settings"]) {
        Ok(s) => s,
        Err(e) => return json!({"ok": false, "error": e}),
    };
    let start = std::time::Instant::now();
    let client = |m: &str| HttpModel::new(settings.api, &settings.base_url, &settings.key, m);
    let mut warmers: Vec<parachute_core::agent::model::Warmer> = Vec::new();
    // The checker model is on the same endpoint, so the planner's connection serves it too.
    warmers.extend(client(&settings.model).warmer());
    if let Some(key) = &settings.jev_key {
        let jev = Jev {
            key: key.clone(),
            model: "jev-latest".into(),
        };
        warmers.extend(jev.warmer());
    }
    let threads: Vec<_> = warmers.into_iter().map(std::thread::spawn).collect();
    for t in threads {
        let _ = t.join();
    }
    json!({"ok": true, "ms": start.elapsed().as_millis() as u64})
}

/// `{"op":"turn","text":"open the calculator and compute","preset":"normal"}`: is this spoken request
/// finished? Answers `{"ok":true,"sense":"complete"|"incomplete"|"unknown","silence_ms":..,"max_silence_ms":..}`
/// with the same word rules and presets as the desktop, so the phone's session can wait for the rest
/// of an unfinished sentence (for at most `max_silence_ms`) instead of running half of it.
pub fn turn(request: &Value) -> Value {
    use parachute_voice::semantic::{Sense, completeness};
    use parachute_voice::turn::{Preset, TurnConfig};
    let preset = Preset::parse(request["preset"].as_str().unwrap_or("")).unwrap_or(Preset::Normal);
    let config = TurnConfig::preset(preset);
    let sense = match completeness(request["text"].as_str().unwrap_or("")) {
        Sense::Complete => "complete",
        Sense::Incomplete => "incomplete",
        Sense::Unknown => "unknown",
    };
    json!({"ok": true, "sense": sense, "preset": preset.name(), "silence_ms": config.silence_ms, "max_silence_ms": config.max_silence_ms})
}

/// `{"op":"question","what":"click \"Delete\"","subject":"1m Timer","app":"Clock","to":"","payment":false}`:
/// how a risky step is asked aloud:
/// `{"ok":true,"say":"Delete 1m Timer?","again":"Sorry, I didn't catch that. Delete 1m Timer?","tap":"A payment needs …"}`.
/// `to` is who gets a message, `payment` comes from the `approve` call, and `tap` is what to say to a
/// spoken yes when it is set: a payment is only allowed by a tap.
pub fn question(request: &Value) -> Value {
    let part = |name: &str| request[name].as_str().unwrap_or("");
    let about = About {
        app: part("app").into(),
        to: part("to").into(),
        payment: request["payment"].as_bool() == Some(true),
    };
    let say = ask::question(part("what"), part("subject"), &about);
    let again = format!("{} {say}", ask::NOT_CLEAR);
    json!({"ok": true, "say": say, "again": again, "tap": ask::NEEDS_A_TAP})
}

/// `{"op":"heard","text":"yes, delete it","question":"Delete it?","offer":"try_again","task":"...","asked":"..."}`:
/// what spoken words mean, by the same rules as on the desktop. `answer` is the answer to `question`
/// (`yes`, `no` or `unclear`), `stop` and `goodbye` are whole utterances, `stops_work` is the looser
/// test for what is said during a task, and `next` reads the words against the `offer` that stands
/// (`again`, `fine`, `no`, `told` with the `task` to run, `stopped`, `later`, or `request`). `only_answer`: a
/// bare yes or no, which is no request when nothing was asked.
pub fn heard(request: &Value) -> Value {
    use parachute_voice::utterance::{halts_work, is_goodbye, is_stop, stops_work};
    let part = |name: &str| request[name].as_str().unwrap_or("");
    let text = part("text");
    let answer = match ask::consent(text, part("question")) {
        _ if stops_work(text, false) => "no",
        Consent::Yes => "yes",
        Consent::No => "no",
        Consent::Unclear => "unclear",
    };
    let next = [Offer::TryAgain, Offer::DidItWork, Offer::Tell, Offer::Retry]
        .into_iter()
        // "That's all, thanks" ends the session; it is no answer, whatever was asked.
        .find(|o| o.name() == part("offer") && !is_goodbye(text))
        .map_or(Next::Request, |o| {
            // Before everything else: as the answer to "Which Anna?" a stop would run the task again.
            // Where nothing was asked it closes the session.
            if stops_work(text, true) {
                if o.asks() { Next::Stopped } else { Next::Request }
            } else {
                ask::after_offer(o, text)
            }
        });
    let mut out = json!({
        "ok": true, "answer": answer, "stop": is_stop(text), "goodbye": is_goodbye(text),
        "stops_work": halts_work(text, false), "next": next.name(), "only_answer": ask::only_an_answer(text),
    });
    if next == Next::Told {
        out["task"] = ask::told(part("task"), part("asked"), text).into();
    }
    out
}

/// `{"op":"test_model","settings":{...}}`: one tiny model call, for the settings screen's Test button.
pub fn test_model(request: &Value) -> Value {
    let settings = match Settings::parse(&request["settings"]) {
        Ok(s) => s,
        Err(e) => return json!({"ok": false, "error": e}),
    };
    let model = HttpModel::new(settings.api, &settings.base_url, &settings.key, &settings.model);
    let msg = Msg {
        user: true,
        text: "Reply with the single word OK.".into(),
    };
    tested(model.complete("You are a connection test.", &[msg]))
}

/// What the Test button is told. A reply without a word is no working model: a task would fail on it.
fn tested(reply: anyhow::Result<Reply>) -> Value {
    match reply {
        Ok(r) if r.text.trim().is_empty() => json!({"ok": false, "error": "the model sent an empty reply"}),
        Ok(r) => json!({"ok": true, "ms": r.ms, "reply": r.text.chars().take(80).collect::<String>()}),
        Err(e) => json!({"ok": false, "error": format!("{e:#}")}),
    }
}

/// `{"op":"test_jev","key":"..."}`: one tiny question to TypeSafe Jev, for "Save and test".
pub fn test_jev(request: &Value) -> Value {
    let key = request["key"].as_str().unwrap_or("").trim();
    if key.is_empty() {
        return json!({"ok": false, "error": "no Jev key"});
    }
    let mut jev = Jev {
        key: key.into(),
        model: "jev-latest".into(),
    };
    let start = std::time::Instant::now();
    match jev.is_done("Say hello", "The screen shows: hello") {
        Ok(_) => json!({"ok": true, "ms": u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX)}),
        Err(e) => json!({"ok": false, "error": format!("{e:#}")}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Fake;
    use parachute_core::agent::decider::Offline;
    use std::sync::Mutex;

    /// Answers with the next scripted reply; the last one repeats.
    struct Scripted(Mutex<Vec<&'static str>>);

    impl Model for Scripted {
        fn name(&self) -> String {
            "scripted".into()
        }
        fn complete(&self, _: &str, _: &[Msg]) -> anyhow::Result<Reply> {
            let mut replies = self.0.lock().map_err(|_| anyhow::anyhow!("poisoned"))?;
            let text = if replies.len() > 1 {
                replies.remove(0)
            } else {
                replies[0]
            };
            // Really taken: the loop times the call itself.
            std::thread::sleep(std::time::Duration::from_millis(7));
            Ok(Reply {
                text: text.into(),
                ms: 7,
                ..Reply::default()
            })
        }
    }

    const DARK: &str = r#"{"note":"turn on dark theme","program":{"version":1,"steps":[{"act":{"window":"com.android.settings","target":{"role":"switch","name":"Dark theme"},"action":"click"}}],"goal":{"exists":{"role":"switch","name":"Dark theme","state":"checked"}}},"finishes_task":true}"#;
    const CALL: &str = r#"{"note":"press call","program":{"version":1,"steps":[{"act":{"window":"com.android.settings","target":{"role":"button","name":"Call"},"action":"click"}}],"goal":{"window":"com.android.settings"}},"finishes_task":true}"#;

    fn calls(phone: &Fake, method: &str) -> usize {
        phone
            .0
            .borrow()
            .calls
            .iter()
            .filter(|c| c.starts_with(method))
            .count()
    }

    #[test]
    fn a_task_runs_in_the_app_and_reports_progress_and_timing() {
        let phone = Fake::default();
        let model = Scripted(Mutex::new(vec![DARK]));
        let out = run(
            phone.clone(),
            "Turn on Dark theme",
            &model,
            &mut Offline,
            &Options::default(),
            false,
        );
        assert_eq!(out["ok"], true, "{out}");
        assert_eq!(out["outcome"]["ok"], true, "{out}");
        // The app is handed "Done.", not the planner's note for its segment.
        assert_eq!(out["user_text"], "Done.", "{out}");
        assert_eq!(out["spoken_text"], "Done.", "{out}");
        let model_ms = out["outcome"]["model_calls_ms"].as_array();
        assert_eq!(model_ms.map(Vec::len), Some(1), "{out}");
        assert!(model_ms.is_some_and(|m| m[0].as_u64() >= Some(7)), "{out}");
        assert_eq!(
            out["outcome"]["turns"][0]["actions"].as_array().map(Vec::len),
            Some(1)
        );
        assert!(phone.0.borrow().dark);
        assert!(calls(&phone, "progress") >= 2);
        assert_eq!(calls(&phone, "approve"), 0);
    }

    const PLAN: &str = "I will open Display settings and switch Dark theme on.";

    fn planned(answer: Value, always: bool, task: &str) -> (Fake, Value) {
        let phone = Fake::default();
        phone.0.borrow_mut().plan = Some(answer);
        let model = Scripted(Mutex::new(vec![PLAN, DARK]));
        let out = run(
            phone.clone(),
            task,
            &model,
            &mut Offline,
            &Options::default(),
            always,
        );
        (phone, out)
    }

    #[test]
    fn with_the_plan_check_nothing_is_done_before_a_yes() {
        let (phone, out) = planned(json!({"answer": "reject"}), true, "Turn on Dark theme");
        assert_eq!(calls(&phone, "plan"), 1);
        assert_eq!(out["outcome"]["ok"], false, "{out}");
        assert_eq!(out["outcome"]["summary"], CANCELLED);
        assert_eq!(out["user_text"], CANCELLED);
        assert!(!phone.0.borrow().dark);
        // No answer at all (the app timed out or was closed) is a no too.
        let (phone, _) = planned(json!({}), true, "Turn on Dark theme");
        assert!(!phone.0.borrow().dark);
    }

    #[test]
    fn a_tapped_or_spoken_yes_starts_the_planned_task() {
        let (phone, out) = planned(json!({"answer": "approve"}), true, "Turn on Dark theme");
        assert_eq!(out["outcome"]["ok"], true, "{out}");
        assert!(phone.0.borrow().dark);
        let (phone, _) = planned(json!({"said": "yes, go ahead"}), true, "Turn on Dark theme");
        assert!(phone.0.borrow().dark);
        let shown = phone
            .0
            .borrow()
            .calls
            .iter()
            .find(|c| c.starts_with("plan"))
            .cloned();
        assert!(shown.is_some_and(|c| c.contains(PLAN)));
    }

    #[test]
    fn plan_first_in_the_request_asks_even_when_the_setting_is_off() {
        let (phone, _) = planned(
            json!({"answer": "reject"}),
            false,
            "Plan first: turn on Dark theme",
        );
        assert_eq!(calls(&phone, "plan"), 1);
        assert!(!phone.0.borrow().dark);
    }

    #[test]
    fn an_unfinished_request_is_told_from_a_finished_one() {
        let judge = |text: &str| turn(&json!({"text": text, "preset": "normal"}));
        let half = judge("open the calculator and");
        assert_eq!(half["sense"], "incomplete", "{half}");
        assert_eq!(half["max_silence_ms"], 1600);
        assert_ne!(judge("turn on dark theme")["sense"], "incomplete");
        // An unknown preset name is the normal one, not an error.
        assert_eq!(turn(&json!({"text": "hi", "preset": "?"}))["preset"], "normal");
    }

    #[test]
    fn a_model_that_answers_nothing_does_not_pass_the_test() {
        let reply = |text: &str| {
            tested(Ok(Reply {
                text: text.into(),
                ..Reply::default()
            }))
        };
        assert_eq!(reply(" \n")["ok"], false);
        assert_eq!(reply("OK")["ok"], true);
    }

    #[test]
    fn a_risky_tap_asks_the_user_and_is_not_made_without_a_yes() {
        for approved in [false, true] {
            let phone = Fake::default();
            phone.0.borrow_mut().approve = approved;
            let model = Scripted(Mutex::new(vec![CALL]));
            let out = run(
                phone.clone(),
                "Call",
                &model,
                &mut Offline,
                &Options::default(),
                false,
            );
            assert_eq!(calls(&phone, "approve"), 1);
            // The app is told which element the question is about, just before it is asked.
            let asked = phone.0.borrow().calls.clone();
            let at = asked.iter().position(|c| c.starts_with("approve")).unwrap();
            assert!(
                asked[at - 1].starts_with("aim") && asked[at - 1].contains(r#""id":4"#),
                "{asked:?}"
            );
            assert_eq!(calls(&phone, "click"), usize::from(approved));
            assert_eq!(out["outcome"]["ok"], approved, "{out}");
        }
    }

    #[test]
    fn the_phone_asks_and_hears_by_the_same_rules_as_the_desktop() {
        let q = question(&json!({"what": "click \"Delete\"", "subject": "1m Timer"}));
        assert_eq!(q["say"], "Delete 1m Timer?");
        // Who gets a message, and a payment: the app passes on what it was asked.
        let send = question(&json!({"what": "click \"Send\"", "app": "Messages", "to": "Anna"}));
        assert_eq!(send["say"], "Send it to Anna, in Messages?");
        let pay = question(&json!({"what": "click \"Pay $49.00\"", "payment": true}));
        assert_eq!(
            pay["say"],
            "This is a payment, so it needs a tap on the pill. Pay $49.00?"
        );
        assert_eq!(pay["tap"], ask::NEEDS_A_TAP);
        let says = |text: &str| heard(&json!({"text": text, "question": "Delete 1m Timer?"}));
        assert_eq!(says("yes")["answer"], "yes");
        assert_eq!(says("no")["answer"], "no");
        assert_eq!(says("wait, stop")["answer"], "no");
        assert_eq!(says("Delete 1m Timer?")["answer"], "unclear");
        assert_eq!(says("")["answer"], "unclear");
        // prepub-voice-safety C1, prepub-astra C2.
        for weak in [
            "Fine, thank you.",
            "Yeah, the",
            "just right",
            "right, right",
            "yes and",
        ] {
            assert_eq!(says(weak)["answer"], "unclear", "{weak}");
        }
        assert_eq!(heard(&json!({}))["answer"], "unclear");
        assert_eq!(says("please stop it now")["stops_work"], true);
        assert_eq!(says("that's all, thanks")["goodbye"], true);
        // No offer stands: words are a request, whatever they are.
        assert_eq!(says("yes")["next"], "request");
        // But a bare answer to nothing is none.
        assert_eq!(says("yes")["only_answer"], true);
        assert_eq!(says("open the clock")["only_answer"], false);
        for text in ["Stop! Don't do that!", "No, don't!", "Wait!"] {
            assert_eq!(says(text)["stops_work"], true, "{text}");
        }
        let offered = |offer: &str, text: &str| {
            heard(&json!({"text": text, "offer": offer, "task": "Write to Anna", "asked": "Which Anna?"}))
        };
        assert_eq!(offered("try_again", "yes")["next"], "again");
        assert_eq!(offered("did_it_work", "no")["next"], "no");
        for text in [
            "stop",
            "stop now",
            "stop that",
            "halt",
            "dừng lại",
            "Stop! Don't do that!",
        ] {
            for offer in ["try_again", "did_it_work", "tell"] {
                let r = offered(offer, text);
                assert_eq!(r["next"], "stopped", "{offer} {text}");
                assert!(r["task"].is_null(), "nothing runs again: {offer} {text}");
            }
        }
        for offer in ["try_again", "did_it_work", "tell"] {
            assert_eq!(
                offered(offer, "That's all, thanks.")["next"],
                "request",
                "{offer}: it closes"
            );
        }
        // "I can't do that": nothing was asked, so a stop closes, and "try again" runs it again.
        assert_eq!(offered("retry", "Try again.")["next"], "again");
        assert_eq!(offered("retry", "stop")["next"], "request");
        assert_eq!(offered("retry", "stop")["stop"], true);
        assert_eq!(offered("retry", "yes")["next"], "later");
        let told = offered("tell", "Anna Schmidt");
        assert_eq!(told["next"], "told");
        assert!(
            told["task"]
                .as_str()
                .is_some_and(|t| t.starts_with("Write to Anna\n") && t.contains("Schmidt"))
        );
    }

    #[test]
    fn stop_ends_the_run_before_the_next_effect() {
        let phone = Fake::default();
        let cancel = Arc::new(AtomicBool::new(true));
        let model = Scripted(Mutex::new(vec![DARK]));
        let opts = Options {
            cancel: Some(cancel),
            ..Options::default()
        };
        let out = run(
            phone.clone(),
            "Turn on Dark theme",
            &model,
            &mut Offline,
            &opts,
            false,
        );
        assert_eq!(out["outcome"]["summary"], agent::STOPPED);
        assert_eq!(out["outcome"]["ok"], false);
        assert_eq!(calls(&phone, "click"), 0);
    }

    #[test]
    fn a_stopped_model_call_returns_at_once() {
        struct Slow;
        impl Model for Slow {
            fn name(&self) -> String {
                "slow".into()
            }
            fn complete(&self, _: &str, _: &[Msg]) -> anyhow::Result<Reply> {
                std::thread::sleep(Duration::from_secs(60));
                Ok(Reply::default())
            }
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let model = Interruptible {
            inner: Arc::new(Slow),
            cancel: Arc::clone(&cancel),
        };
        let stopper = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            cancel.store(true, Ordering::Relaxed);
        });
        let start = std::time::Instant::now();
        assert!(model.complete("s", &[]).is_err());
        assert!(start.elapsed() < Duration::from_secs(10));
        stopper.join().ok();
    }

    #[test]
    fn settings_need_a_key_and_a_model_and_refuse_public_cleartext() {
        let ok = json!({"api": "anthropic", "base_url": "http://10.100.10.12:8317", "key": "k", "model": "m", "check_model": " "});
        let s = Settings::parse(&ok).unwrap();
        assert_eq!((s.api, s.check_model, s.jev_key), (Api::Anthropic, None, None));
        assert_eq!(
            Settings::parse(&json!({"api": "openai", "key": "k", "model": "m"}))
                .unwrap()
                .base_url,
            "https://api.openai.com"
        );
        assert!(
            Settings::parse(&json!({"key": "k"}))
                .unwrap_err()
                .contains("model")
        );
        assert!(
            Settings::parse(&json!({"model": "m"}))
                .unwrap_err()
                .contains("key")
        );
        assert!(Settings::parse(&json!({"api": "x", "key": "k", "model": "m"})).is_err());
        let public = json!({"base_url": "http://api.example.com", "key": "sk-secret", "model": "m"});
        let e = Settings::parse(&public).unwrap_err();
        assert!(e.contains("https") && !e.contains("sk-secret"));
    }

    #[test]
    fn cleartext_is_for_private_hosts_only() {
        for url in [
            "http://10.100.10.12:8317",
            "http://192.168.1.5/v1",
            "http://172.20.0.1",
            "http://100.101.102.103:8080",
            "http://127.0.0.1:11434",
            "http://localhost:11434",
            "http://[fd7a:115c:a1e0::1]:8317",
            "http://gateway:8317",
            "http://box.tailnet-1234.ts.net",
            "http://nas.local",
            "https://api.anthropic.com",
        ] {
            assert!(check_url(url).is_ok(), "{url}");
        }
        for url in [
            "http://8.8.8.8",
            "http://100.200.1.1",
            "http://172.32.0.1",
            "http://api.openai.com",
            "http://user@10.0.0.1",
            "ftp://10.0.0.1",
            "10.0.0.1:8317",
            "http://",
        ] {
            assert!(check_url(url).is_err(), "{url}");
        }
    }

    #[test]
    fn a_jev_test_needs_a_key() {
        for request in [json!({}), json!({"key": "  "})] {
            assert_eq!(test_jev(&request)["ok"], json!(false));
        }
    }
}
