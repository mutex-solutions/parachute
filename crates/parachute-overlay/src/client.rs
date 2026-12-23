//! The agent's side of the UI socket: send events, get Stop and answers back.
//! Everything is best effort: with no UI running, `connect` gives `None` and the agent runs as before.
use parachute_core::ui_event::{Refusal, UiEvent, UiReply, socket_path};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A connection to the overlay.
pub struct UiClient {
    stream: Mutex<UnixStream>,
    /// Set when the user presses Stop or Esc. Give it to the agent loop as its cancel flag.
    pub cancel: Arc<AtomicBool>,
    /// Set when the user closes the assistant.
    pub dismissed: Arc<AtomicBool>,
    replies: Mutex<Receiver<UiReply>>,
    next_id: AtomicU64,
}

impl UiClient {
    /// Connect to the overlay, if one is listening.
    pub fn connect() -> Option<Self> {
        Self::connect_to(&socket_path()?)
    }

    pub fn connect_to(path: &Path) -> Option<Self> {
        let stream = UnixStream::connect(path).ok()?;
        let reader = stream.try_clone().ok()?;
        let cancel = Arc::new(AtomicBool::new(false));
        let dismissed = Arc::new(AtomicBool::new(false));
        let (tx, rx) = channel();
        let (c, d) = (cancel.clone(), dismissed.clone());
        std::thread::spawn(move || {
            for line in BufReader::new(reader).lines() {
                let Ok(line) = line else { break };
                match UiReply::parse(&line) {
                    Some(UiReply::Stop) => c.store(true, Ordering::SeqCst),
                    Some(UiReply::Dismissed) => {
                        d.store(true, Ordering::SeqCst);
                        let _ = tx.send(UiReply::Dismissed);
                    }
                    Some(r) => {
                        if tx.send(r).is_err() {
                            break;
                        }
                    }
                    None => {}
                }
            }
        });
        // Ids start at a per-process base, so two agents never share one.
        let base = u64::from(std::process::id()) << 20;
        Some(Self {
            stream: Mutex::new(stream),
            cancel,
            dismissed,
            replies: Mutex::new(rx),
            next_id: AtomicU64::new(base),
        })
    }

    /// Send one event. Errors are ignored: the UI is optional.
    pub fn send(&self, ev: &UiEvent) {
        if let Ok(mut s) = self.stream.lock() {
            let _ = writeln!(s, "{}", ev.to_line());
        }
    }

    fn wait<T>(&self, timeout: Duration, mut pick: impl FnMut(&UiReply) -> Option<T>) -> Option<T> {
        let rx = self.replies.lock().ok()?;
        let end = Instant::now() + timeout;
        loop {
            match rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
                Ok(UiReply::Dismissed) => return None,
                Ok(r) => {
                    if let Some(answer) = pick(&r) {
                        return Some(answer);
                    }
                }
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => return None,
            }
        }
    }

    /// Ask the user to allow a risky action. No answer in time is a no.
    pub fn approve(&self, what: &str, timeout: Duration) -> bool {
        self.ask(self.new_id(), what, false, timeout).is_ok()
    }

    /// An id for a question of this client.
    pub fn new_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::SeqCst)
    }

    /// [`UiClient::approve`] with an id from [`UiClient::new_id`], and why it was not allowed.
    pub fn ask(&self, id: u64, what: &str, payment: bool, timeout: Duration) -> Result<(), Refusal> {
        self.send(&UiEvent::Approval {
            id,
            what: what.to_string(),
            timeout_ms: timeout.as_millis() as u32,
            payment,
        });
        // The UI enforces the time-out; the margin covers a hovering pointer.
        self.wait(timeout * 4 + Duration::from_secs(5), |r| match r {
            UiReply::ApprovalReply { id: got, allow, why } if *got == id => Some(if *allow {
                Ok(())
            } else {
                Err(why.unwrap_or_default())
            }),
            _ => None,
        })
        // The surface went away: nobody said no.
        .unwrap_or(Err(Refusal::NoAnswer))
    }

    /// Ask the user to confirm a plan.
    pub fn confirm_plan(&self, tldr: &str, timeout: Duration) -> bool {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        self.send(&UiEvent::PlanCheck {
            id,
            tldr: tldr.to_string(),
            timeout_ms: timeout.as_millis() as u32,
        });
        self.wait(timeout * 4 + Duration::from_secs(5), |r| match r {
            UiReply::PlanReply { id: got, ok } if *got == id => Some(*ok),
            _ => None,
        })
        .unwrap_or(false)
    }
}

/// Send one control event to a running overlay and wait briefly for a status line.
/// `None` when no overlay is listening.
pub fn control(ev: &UiEvent) -> Option<String> {
    let path = socket_path()?;
    let mut s = UnixStream::connect(path).ok()?;
    s.set_read_timeout(Some(Duration::from_millis(600))).ok()?;
    writeln!(s, "{}", ev.to_line()).ok()?;
    writeln!(s, "{}", UiEvent::Ping.to_line()).ok()?;
    let mut reader = BufReader::new(s);
    let mut line = String::new();
    for _ in 0..16 {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                if let Some(UiReply::Status { phase }) = UiReply::parse(&line) {
                    return Some(phase);
                }
            }
        }
    }
    Some("unknown".into())
}
