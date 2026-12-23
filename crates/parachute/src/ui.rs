//! The CLI's link to the on-screen overlay (`parachute overlay`): progress goes out,
//! Stop and approvals come back. With no overlay running every call is a no-op.
use parachute_core::agent::policy::Approver;
use parachute_core::ui_event::{ActionKind, Refusal, UiEvent, level_from_rms};
use parachute_overlay::client::UiClient;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

static CLIENT: OnceLock<Option<UiClient>> = OnceLock::new();
static WANT: AtomicBool = AtomicBool::new(false);

/// How long an approval waits for the user. No answer is a no.
pub const APPROVAL_TIMEOUT: Duration = Duration::from_secs(20);
/// How long a plan waits for its answer (the voice session waits as long).
const PLAN_TIMEOUT: Duration = Duration::from_secs(30);

/// Ask for an overlay even if none is running (`parachute run --ui`): one is started for this task.
pub fn want() {
    WANT.store(true, Ordering::SeqCst);
}

/// Start an overlay that leaves by itself after the task.
fn spawn_overlay(args: &[&str]) -> std::io::Result<()> {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    Command::new(std::env::current_exe()?)
        .arg("overlay")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map(|_| ())
}

/// The connection to the overlay, made on first use.
pub fn client() -> Option<&'static UiClient> {
    CLIENT
        .get_or_init(|| {
            if std::env::var("PARACHUTE_UI").is_ok_and(|v| v.trim() == "0") {
                return None;
            }
            if let Some(c) = UiClient::connect() {
                return Some(c);
            }
            let asked =
                WANT.load(Ordering::SeqCst) || std::env::var("PARACHUTE_UI").is_ok_and(|v| v.trim() == "1");
            if !asked || std::env::var_os("WAYLAND_DISPLAY").is_none() || spawn_overlay(&[]).is_err() {
                return None;
            }
            for _ in 0..40 {
                std::thread::sleep(Duration::from_millis(50));
                if let Some(c) = UiClient::connect() {
                    return Some(c);
                }
            }
            None
        })
        .as_ref()
}

/// Send one event to the overlay. With no overlay on screen the bar item still learns what
/// goes on, from the state file (`$XDG_RUNTIME_DIR/parachute/state.json`).
pub fn emit(ev: UiEvent) {
    match client() {
        Some(c) => c.send(&ev),
        None => {
            if let Some(status) = bar_status(&ev) {
                let _ = crate::shell::state::write(&status, Some(std::process::id()));
            }
        }
    }
}

/// What the bar item shows for an event, when no pill is there to ask.
fn bar_status(ev: &UiEvent) -> Option<crate::shell::state::Status> {
    use crate::shell::state::{State, Status};
    let (state, detail) = match ev {
        UiEvent::Listening | UiEvent::Idle => (State::Listening, String::new()),
        UiEvent::Heard { text } => (State::Thinking, text.clone()),
        UiEvent::Working { task } => (State::Thinking, task.clone()),
        UiEvent::Step { title, .. } => (State::Working, title.clone()),
        UiEvent::Doing { text } => (State::Working, text.clone()),
        UiEvent::Checking => (State::Working, "Checking the result".into()),
        UiEvent::Done { summary, .. } if summary == parachute_core::agent::STOPPED => {
            (State::Idle, String::new())
        }
        // The words for the person; the summary is the log's.
        UiEvent::Done {
            ok, summary, text, ..
        } => (
            if *ok { State::Done } else { State::Error },
            if text.trim().is_empty() { summary } else { text }.clone(),
        ),
        UiEvent::Error { message } => (State::Error, message.clone()),
        UiEvent::Dismiss => (State::Idle, String::new()),
        _ => return None,
    };
    Some(Status {
        state,
        detail,
        open: false,
    })
}

/// The run's cancel flag. There always is one, so that every model call can be stopped (and
/// watched, see `stoppable`). With an overlay on screen its Stop button and Esc cancel the run;
/// when the caller has a flag of its own (the voice session's "stop"), the pill's Stop sets
/// that one too, until `over` is set.
pub fn cancel_flag(
    own: Option<std::sync::Arc<AtomicBool>>,
    over: &std::sync::Arc<AtomicBool>,
) -> std::sync::Arc<AtomicBool> {
    let Some(c) = client() else {
        return own.unwrap_or_default();
    };
    c.cancel.store(false, Ordering::SeqCst);
    let Some(own) = own else {
        return c.cancel.clone();
    };
    let (pill, to, over) = (c.cancel.clone(), own.clone(), over.clone());
    std::thread::spawn(move || {
        while !over.load(Ordering::SeqCst) {
            if pill.load(Ordering::SeqCst) {
                to.store(true, Ordering::SeqCst);
                break;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
    });
    own
}

/// Sets its flag when dropped: a run is over however it ends.
#[derive(Default)]
pub struct Over(pub std::sync::Arc<AtomicBool>);

impl Drop for Over {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// The session listens for a request: the pill says so at first; between two requests it
/// rests as the small capsule with the live microphone dot.
pub fn listening(first: bool) {
    emit(if first { UiEvent::Listening } else { UiEvent::Idle });
}

/// Forward one line of the agent loop's progress log.
pub fn progress(line: &str) {
    if let Some(ev) = UiEvent::from_progress(line) {
        emit(ev);
    }
}

/// An owned approver that asks in the pill, when an overlay is running.
pub fn approver() -> Option<Box<dyn Approver>> {
    struct Pill;
    impl Approver for Pill {
        fn approve(&mut self, what: &str) -> bool {
            client().is_some_and(|c| c.approve(what, APPROVAL_TIMEOUT))
        }
    }
    client().map(|_| Box::new(Pill) as Box<dyn Approver>)
}

/// Whether the pill's Stop or Esc was used in this run. [`cancel_flag`] passes it on a moment later.
pub fn stopped() -> bool {
    client().is_some_and(|c| c.cancel.load(Ordering::SeqCst) || c.dismissed.load(Ordering::SeqCst))
}

/// Whether the pill was closed (not only stopped).
pub fn closed() -> bool {
    client().is_some_and(|c| c.dismissed.load(Ordering::SeqCst))
}

/// A risky step on show in the pill.
pub struct Card {
    pub id: u64,
    pub reply: Receiver<Result<(), Refusal>>,
}

/// Ask about a risky step in the pill. The answer (a click, a spoken one sent as
/// [`UiEvent::Answered`], or no for the time-out) comes on the channel. `None`: there is no pill.
pub fn ask_step(what: &str, payment: bool) -> Option<Card> {
    let c = client()?;
    let (tx, reply) = channel();
    let id = c.new_id();
    let what = what.to_string();
    std::thread::spawn(move || {
        let _ = tx.send(c.ask(id, &what, payment, APPROVAL_TIMEOUT));
    });
    Some(Card { id, reply })
}

/// A plan approver that shows the plan in the pill, when an overlay is running.
pub fn plan_approver() -> Option<Box<dyn parachute_core::agent::plan::PlanApprover>> {
    use parachute_core::agent::plan::{PlanApprover, PlanDecision, PlanRequest};
    struct Pill;
    impl PlanApprover for Pill {
        fn review(&mut self, r: &PlanRequest) -> PlanDecision {
            if client().is_some_and(|c| c.confirm_plan(r.plan, PLAN_TIMEOUT)) {
                PlanDecision::Approve
            } else {
                PlanDecision::Reject
            }
        }
    }
    client().map(|_| Box::new(Pill) as Box<dyn PlanApprover>)
}

/// A plan on show in the pill while the voice session asks for the answer aloud.
/// Dropping it withdraws the card's say: a spoken answer came first.
pub struct PlanCard(std::sync::Arc<AtomicBool>);

impl Drop for PlanCard {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// Show `plan` in the pill beside the spoken question. A click on Start or Cancel is passed
/// to the listening session's own socket as `approve` / `reject`.
pub fn show_plan(plan: &str) -> PlanCard {
    let over = std::sync::Arc::new(AtomicBool::new(false));
    if let Some(c) = client() {
        let (over, plan) = (over.clone(), plan.to_string());
        std::thread::spawn(move || {
            let ok = c.confirm_plan(&plan, PLAN_TIMEOUT);
            if over.load(Ordering::SeqCst) {
                return;
            }
            if let Ok(path) = parachute_voice::control::socket_path() {
                let _ = parachute_voice::control::send(&path, if ok { "approve" } else { "reject" });
            }
        });
    }
    PlanCard(over)
}

/// The hook for `LinuxBackend::on_effect`: marks where the agent acts, and tells the overlay
/// about the agent's own key presses (so its Escape is not taken for the user's).
pub fn effect_hook() -> Option<parachute_linux::EffectHook> {
    use parachute_linux::EffectKind;
    client()?;
    Some(Box::new(|n| {
        if let Some(chord) = &n.chord {
            emit(UiEvent::AgentKey { chord: chord.clone() });
        }
        emit(UiEvent::Action {
            label: n.label.clone(),
            kind: match n.kind {
                EffectKind::Click => ActionKind::Click,
                EffectKind::Focus => ActionKind::Focus,
                EffectKind::Type => ActionKind::Type,
                EffectKind::Key => ActionKind::Key,
                EffectKind::Other => ActionKind::Other,
            },
            rect: n.rect,
        });
    }))
}

/// Pass microphone chunks through and report their level to the overlay.
pub fn tap_level(rx: Receiver<Vec<i16>>) -> Receiver<Vec<i16>> {
    let Some(c) = client() else {
        return rx;
    };
    let (tx, out) = channel();
    std::thread::spawn(move || {
        for chunk in rx {
            // 20 ms windows, so the smoke follows syllables.
            for part in chunk.chunks(320) {
                let sum: f64 = part.iter().map(|s| f64::from(*s) * f64::from(*s)).sum();
                let rms = (sum / part.len().max(1) as f64).sqrt() as f32;
                c.send(&UiEvent::Level {
                    level: level_from_rms(rms),
                });
            }
            if tx.send(chunk).is_err() {
                break;
            }
        }
    });
    out
}

/// Tell a `parachute listen` that runs without a pill to stop: its work, or the recording
/// (which is then thrown away, not carried out). False: there is none, or it does nothing.
fn stop_listener() -> bool {
    use parachute_voice::control::{send, socket_path};
    let Ok(path) = socket_path() else {
        return false;
    };
    let ask = |msg: &str| send(&path, msg).ok().flatten().unwrap_or_default();
    let status = ask("status");
    let reply = match status.split(' ').next().unwrap_or("") {
        "listening" => ask("dismiss"),
        "working" | "confirming" => ask("stop"),
        _ => return false,
    };
    !reply.is_empty() && reply != "idle"
}

/// `parachute stop`: end the current work. `key` marks the Escape binding.
pub fn stop(key: bool) -> i32 {
    let pill = parachute_overlay::client::control(&UiEvent::StopRequest { from_key: key });
    // The pill knows whether an Escape came from the user or from the agent itself, so with
    // a pill the key is its business alone.
    let runs = if key && pill.is_some() {
        0
    } else {
        crate::runs::stop_all()
    };
    let voice = pill.is_none() && stop_listener();
    if let Some(phase) = pill {
        eprintln!("parachute: stop sent (overlay: {phase})");
        return 0;
    }
    // No overlay: if a crashed one left Escape bound to us, give the key back.
    if key {
        parachute_overlay::hypr::unbind_escape();
    }
    if runs > 0 || voice {
        eprintln!("parachute: stop sent");
        return 0;
    }
    eprintln!("parachute: nothing is running");
    1
}

/// The menu's Quit: close the pill or the listening session, and stop what runs without one.
pub fn quit() {
    let pill = parachute_overlay::client::control(&UiEvent::Dismiss).is_some();
    let runs = crate::runs::stop_all();
    let voice = !pill
        && parachute_voice::control::socket_path()
            .is_ok_and(|p| matches!(parachute_voice::control::send(&p, "dismiss"), Ok(Some(_))));
    // What was stopped writes its own end. A state nobody owns any more is cleared.
    if !pill && runs == 0 && !voice {
        let _ = std::fs::remove_file(crate::shell::state::state_file());
    }
}

/// `parachute assistant toggle|open|close|status`.
pub fn assistant(action: &str) -> anyhow::Result<i32> {
    let running = parachute_overlay::client::control(&UiEvent::Ping);
    match (action, running) {
        ("status", Some(phase)) => println!("{phase}"),
        ("status", None) => println!("closed"),
        ("toggle" | "close", Some(_)) => {
            parachute_overlay::client::control(&UiEvent::Dismiss);
        }
        ("close", None) => {}
        ("toggle" | "open", None) => {
            spawn_overlay(&["--assistant"])?;
            // The pill leaves at once when its listening session cannot start (no speech
            // set up, no microphone). A key press must never end in nothing at all.
            if !crate::shell::menu::came_up() {
                // Name the cause when it is known: no speech service is the usual one.
                let (title, body, page) = if parachute_voice::stt::from_env().is_err() {
                    (
                        "Parachute cannot hear you yet",
                        "Choose how it hears you on the Setup page.",
                        "setup",
                    )
                } else {
                    (
                        "Parachute could not start listening",
                        "Check the microphone on the Voice page, and the speech service on Setup.",
                        "voice",
                    )
                };
                crate::shell::menu::tell(title, body, Some(page));
                return Ok(1);
            }
        }
        ("open", Some(_)) => {}
        (other, _) => anyhow::bail!("unknown action {other:?}: use toggle, open, close or status"),
    }
    Ok(0)
}

/// `parachute overlay`: run the overlay in this process.
pub fn overlay(
    demo: bool,
    open: bool,
    assistant: bool,
    shots: Option<std::path::PathBuf>,
) -> anyhow::Result<()> {
    if let Some(dir) = shots {
        let mut theme = parachute_overlay::theme::current();
        theme.font = parachute_overlay::hypr::mono_font();
        for f in parachute_overlay::shots::write(&dir, &theme, 2.0)? {
            println!("{}", f.display());
        }
        return Ok(());
    }
    let listen = if assistant {
        let exe = std::env::current_exe()?.to_string_lossy().into_owned();
        let mut cmd = vec![exe, "listen".to_string()];
        if let Ok(extra) = std::env::var("PARACHUTE_ASSISTANT_ARGS") {
            cmd.extend(extra.split_whitespace().map(str::to_string));
        }
        Some(cmd)
    } else {
        None
    };
    parachute_overlay::run(parachute_overlay::Options {
        assistant: listen,
        open,
        demo,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::state::State;

    #[test]
    fn the_bar_follows_a_run_without_a_pill() {
        let state = |ev: UiEvent| bar_status(&ev).map(|s| s.state);
        assert_eq!(
            state(UiEvent::Working { task: "t".into() }),
            Some(State::Thinking)
        );
        let step = UiEvent::Step {
            index: 1,
            title: "Open Files".into(),
        };
        assert_eq!(bar_status(&step).map(|s| s.detail), Some("Open Files".into()));
        let done = |ok: bool, summary: &str| UiEvent::Done {
            ok,
            summary: summary.into(),
            text: String::new(),
            ms: 1,
        };
        assert_eq!(state(done(true, "ok")), Some(State::Done));
        assert_eq!(state(done(false, "no model")), Some(State::Error));
        assert_eq!(
            state(done(false, parachute_core::agent::STOPPED)),
            Some(State::Idle)
        );
        assert_eq!(state(UiEvent::Level { level: 0.5 }), None);
    }

    #[test]
    fn a_run_without_a_pill_can_be_stopped_too() {
        let over = Over::default();
        let flag = over.0.clone();
        // No overlay is asked for in tests, and nobody gave a flag of their own.
        let cancel = cancel_flag(None, &over.0);
        assert!(!cancel.load(Ordering::SeqCst));
        drop(over);
        assert!(flag.load(Ordering::SeqCst));
    }
}
