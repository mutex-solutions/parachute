//! The CLI's link to the on-screen overlay (`parachute overlay`): progress goes out,
//! Stop and approvals come back. With no overlay running every call is a no-op.
use parachute_core::agent::policy::Approver;
use parachute_core::ui_event::{ActionKind, UiEvent, level_from_rms};
use parachute_overlay::client::UiClient;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

static CLIENT: OnceLock<Option<UiClient>> = OnceLock::new();
static WANT: AtomicBool = AtomicBool::new(false);

/// How long an approval waits for the user. No answer is a no.
const APPROVAL_TIMEOUT: Duration = Duration::from_secs(20);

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

/// Send one event to the overlay.
pub fn emit(ev: UiEvent) {
    if let Some(c) = client() {
        c.send(&ev);
    }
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

/// `parachute stop`: end the current work. `key` marks the Escape binding.
pub fn stop(key: bool) -> i32 {
    match parachute_overlay::client::control(&UiEvent::StopRequest { from_key: key }) {
        Some(phase) => {
            eprintln!("parachute: stop sent (overlay: {phase})");
            0
        }
        None => {
            // No overlay: if a crashed one left Escape bound to us, give the key back.
            if key {
                parachute_overlay::hypr::unbind_escape();
            }
            eprintln!("parachute: nothing is running");
            1
        }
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
        ("toggle" | "open", None) => spawn_overlay(&["--assistant"])?,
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
        let mut theme = parachute_overlay::theme::load();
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
