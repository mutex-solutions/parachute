//! A model call the user can stop.
//!
//! A model call blocks until the server answers, and a slow server can take a
//! minute. The agent loop looks at its cancel flag only between calls, so "stop"
//! would wait that long. [`Stoppable`] runs each call on its own thread and returns
//! an error the moment the flag is set; the abandoned call ends on its own, unseen. It also
//! says so once when the server is silent for long, so that a dead network is no riddle.

use anyhow::{Result, bail};
use parachute_core::agent::model::{Model, Msg, Reply, Warmer};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

/// How often a waiting call looks at the flag.
const POLL: Duration = Duration::from_millis(20);
/// After how much silence the user is told that the model is what takes so long.
const SLOW: Duration = Duration::from_secs(8);
/// The progress line for it.
const WAITING: &str = "status: Still waiting for the model";
/// The error of a stopped call.
pub const STOPPED: &str = "stopped by the user";

/// `inner`, with calls that end when `cancel` is set.
pub struct Stoppable {
    inner: Arc<dyn Model + Send + Sync>,
    cancel: Arc<AtomicBool>,
    slow: Duration,
    /// Gets the progress line of a slow call.
    tell: fn(&str),
}

impl Stoppable {
    pub fn new(inner: Box<dyn Model + Send + Sync>, cancel: Arc<AtomicBool>) -> Self {
        Self {
            inner: Arc::from(inner),
            cancel,
            slow: SLOW,
            tell: |line| {
                eprintln!("{line}");
                crate::ui::progress(line);
            },
        }
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }
}

/// What the calling thread gets from a streamed call.
enum Piece {
    Text(String),
    Done(Result<Reply>),
}

impl Model for Stoppable {
    fn name(&self) -> String {
        self.inner.name()
    }

    fn warmer(&self) -> Option<Warmer> {
        self.inner.warmer()
    }

    fn complete(&self, system: &str, messages: &[Msg]) -> Result<Reply> {
        if self.cancelled() {
            bail!(STOPPED);
        }
        let (tx, rx) = mpsc::channel();
        let (inner, system, messages) = (self.inner.clone(), system.to_string(), messages.to_vec());
        std::thread::spawn(move || {
            let _ = tx.send(inner.complete(&system, &messages));
        });
        loop {
            match rx.recv_timeout(POLL) {
                Ok(reply) => return reply,
                Err(RecvTimeoutError::Timeout) if self.cancelled() => bail!(STOPPED),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => bail!("the model call ended without a reply"),
            }
        }
    }

    fn stream(&self, system: &str, messages: &[Msg], on_text: &mut dyn FnMut(&str) -> bool) -> Result<Reply> {
        if self.cancelled() {
            bail!(STOPPED);
        }
        let (tx, rx) = mpsc::channel();
        let enough = Arc::new(AtomicBool::new(false));
        let (inner, system, messages) = (self.inner.clone(), system.to_string(), messages.to_vec());
        let (tx2, enough2) = (tx.clone(), enough.clone());
        std::thread::spawn(move || {
            let reply = inner.stream(&system, &messages, &mut |text| {
                tx2.send(Piece::Text(text.to_string())).is_ok() && !enough2.load(Ordering::SeqCst)
            });
            let _ = tx.send(Piece::Done(reply));
        });
        // The text handed over so far: a reply stopped early ends there.
        let mut seen = String::new();
        let start = Instant::now();
        let mut told = false;
        loop {
            match rx.recv_timeout(POLL) {
                Ok(Piece::Text(text)) => {
                    if !enough.load(Ordering::SeqCst) {
                        seen.push_str(&text);
                        if !on_text(&text) {
                            enough.store(true, Ordering::SeqCst);
                        }
                    }
                }
                Ok(Piece::Done(reply)) => {
                    return reply.map(|mut r| {
                        if enough.load(Ordering::SeqCst) && r.text.starts_with(&seen) {
                            r.text.truncate(seen.len());
                        }
                        r
                    });
                }
                Err(RecvTimeoutError::Timeout) if self.cancelled() => {
                    enough.store(true, Ordering::SeqCst);
                    bail!(STOPPED);
                }
                Err(RecvTimeoutError::Timeout) => {
                    if !told && seen.is_empty() && start.elapsed() >= self.slow {
                        told = true;
                        (self.tell)(WAITING);
                    }
                }
                Err(RecvTimeoutError::Disconnected) => bail!("the model call ended without a reply"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Answers after a wait, in three pieces when streamed.
    struct Slow(Duration);

    impl Model for Slow {
        fn name(&self) -> String {
            "slow".into()
        }
        fn complete(&self, _: &str, _: &[Msg]) -> Result<Reply> {
            std::thread::sleep(self.0);
            Ok(Reply {
                text: "one two three".into(),
                ..Reply::default()
            })
        }
        fn stream(&self, _: &str, _: &[Msg], on_text: &mut dyn FnMut(&str) -> bool) -> Result<Reply> {
            let mut text = String::new();
            for piece in ["one ", "two ", "three"] {
                std::thread::sleep(self.0);
                text.push_str(piece);
                if !on_text(piece) {
                    break;
                }
            }
            Ok(Reply {
                text,
                ..Reply::default()
            })
        }
    }

    #[test]
    fn a_call_ends_when_the_user_stops() {
        let cancel = Arc::new(AtomicBool::new(false));
        let m = Stoppable::new(Box::new(Slow(Duration::from_secs(60))), cancel.clone());
        let c = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            c.store(true, Ordering::SeqCst);
        });
        let t = Instant::now();
        let err = m.complete("", &[]).unwrap_err();
        assert_eq!(err.to_string(), STOPPED);
        assert!(t.elapsed() < Duration::from_secs(10));
        // Streamed calls too, and a call after the stop does not start.
        cancel.store(false, Ordering::SeqCst);
        let c = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            c.store(true, Ordering::SeqCst);
        });
        let t = Instant::now();
        assert!(m.stream("", &[], &mut |_| true).is_err());
        assert!(t.elapsed() < Duration::from_secs(10));
        assert!(m.complete("", &[]).is_err());
    }

    #[test]
    fn a_silent_server_is_mentioned_once() {
        static LINES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
        // Long enough to be looked at several times before the first words come.
        let mut m = Stoppable::new(
            Box::new(Slow(Duration::from_millis(600))),
            Arc::new(AtomicBool::new(false)),
        );
        m.tell = |l| LINES.lock().unwrap().push(l.into());
        // In time: nothing is said.
        m.stream("", &[], &mut |_| true).unwrap();
        assert!(LINES.lock().unwrap().is_empty());
        m.slow = Duration::from_millis(40);
        m.stream("", &[], &mut |_| true).unwrap();
        assert_eq!(*LINES.lock().unwrap(), [WAITING]);
    }

    #[test]
    fn replies_pass_through_and_a_stream_can_be_cut() {
        let m = Stoppable::new(
            Box::new(Slow(Duration::from_millis(20))),
            Arc::new(AtomicBool::new(false)),
        );
        assert_eq!(m.complete("", &[]).unwrap().text, "one two three");
        let mut got = Vec::new();
        let r = m
            .stream("", &[], &mut |t| {
                got.push(t.to_string());
                true
            })
            .unwrap();
        assert_eq!(
            (got.concat().as_str(), r.text.as_str()),
            ("one two three", "one two three")
        );
        // The reader says "enough" after the first piece: the reply ends there.
        let r = m.stream("", &[], &mut |_| false).unwrap();
        assert_eq!(r.text, "one ");
        assert_eq!(m.name(), "slow");
    }
}
