//! One `parachute listen` at a time, controlled from key bindings and the pill.
//!
//! The first instance owns a Unix socket in `$XDG_RUNTIME_DIR`. A second
//! invocation connects instead and sends one line; the owner answers with one line.
//! The same shape as Omarchy's dictation adapters (`start|stop|toggle`).
//!
//! | Message | While listening | While it asks about a plan | While working |
//! |---|---|---|---|
//! | `toggle` (the key again) | ends the recording; with nothing said the assistant closes: `stopped` | rejects and closes: `dismissed` | stops the work and closes: `dismissed` |
//! | `stop` (Esc, or the release of a held key) | as `toggle`: `stopped` | rejects: `rejected` | stops the work, stays open: `cancelled` |
//! | `cancel` | `idle` | rejects: `rejected` | stops the work: `cancelled` |
//! | `dismiss` (the close button) | closes: `dismissed` | closes: `dismissed` | stops and closes: `dismissed` |
//! | `approve` / `reject` (the pill's Yes / No) | `idle` | `approved` / `rejected` | `idle` |
//! | `status` | `listening <level>` | `confirming <level>` | `working <level>` |
//!
//! `<level>` is the microphone level in dBFS, for a level meter.

use anyhow::{Context, Result, bail};
use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

/// What the owner is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Phase {
    Listening = 0,
    Working = 1,
    Idle = 2,
    /// Waiting for the user's yes or no to a plan.
    Confirming = 3,
}

/// The user's answer to a plan, given through the socket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Approve,
    Reject,
}

/// The flags the socket sets and the session reads.
#[derive(Clone, Default)]
pub struct Signals {
    /// End the current recording now.
    pub stop: Arc<AtomicBool>,
    /// Stop the work in progress (the agent loop's cancel flag).
    pub cancel: Arc<AtomicBool>,
    /// Close the assistant.
    pub dismiss: Arc<AtomicBool>,
    /// The user pressed stop during this work. Unlike `cancel`, which a spoken
    /// continuation also sets, it is not taken back when the work starts again.
    halted: Arc<AtomicBool>,
    /// 0: none, 1: approve, 2: reject.
    answer: Arc<AtomicU8>,
    /// Microphone level in tenths of dBFS.
    pub level: Arc<AtomicI32>,
    phase: Arc<AtomicU8>,
}

impl Signals {
    pub fn phase(&self) -> Phase {
        match self.phase.load(Ordering::SeqCst) {
            0 => Phase::Listening,
            1 => Phase::Working,
            3 => Phase::Confirming,
            _ => Phase::Idle,
        }
    }

    /// The answer given through the socket since the last call, if any.
    pub fn take_answer(&self) -> Option<Answer> {
        match self.answer.swap(0, Ordering::SeqCst) {
            1 => Some(Answer::Approve),
            2 => Some(Answer::Reject),
            _ => None,
        }
    }

    pub fn dismissed(&self) -> bool {
        self.dismiss.load(Ordering::SeqCst)
    }

    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    /// True when a key or button stopped the work, whatever was said meanwhile.
    pub fn halted(&self) -> bool {
        self.halted.load(Ordering::SeqCst)
    }
}

/// The socket path: `$XDG_RUNTIME_DIR/parachute-listen.sock`, or
/// `~/.local/state/parachute/listen.sock` without a runtime dir.
pub fn socket_path() -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty()) {
        return Ok(PathBuf::from(dir).join("parachute-listen.sock"));
    }
    let home = std::env::var_os("HOME").context("neither XDG_RUNTIME_DIR nor HOME is set")?;
    Ok(PathBuf::from(home).join(".local/state/parachute/listen.sock"))
}

/// The owner side: holds the socket and the flags the session reads.
pub struct Control {
    path: PathBuf,
    /// Set when a client asks to stop the current recording.
    pub stop: Arc<AtomicBool>,
    pub signals: Signals,
    /// The socket file's inode: only our own file is removed at the end.
    inode: Option<u64>,
    closing: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

/// Result of [`claim`].
pub enum Claim {
    /// This process is the only `parachute listen`.
    Owner(Control),
    /// Another one is running; it answered this.
    Sent(String),
}

/// Send `msg` to a running instance. `Ok(None)` when none is running.
pub fn send(path: &Path, msg: &str) -> Result<Option<String>> {
    let mut s = match UnixStream::connect(path) {
        Ok(s) => s,
        Err(_) => return Ok(None),
    };
    s.set_read_timeout(Some(Duration::from_secs(2)))?;
    let mut line = String::new();
    let asked = writeln!(s, "{msg}").and_then(|()| BufReader::new(s).read_line(&mut line));
    match asked {
        Ok(_) => Ok(Some(line.trim().to_string())),
        // It went away while we asked.
        Err(e) if matches!(e.kind(), ErrorKind::ConnectionReset | ErrorKind::BrokenPipe) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Held while the socket file is looked at and replaced, so that two starts at the
/// same moment cannot both become the owner.
fn lock(path: &Path) -> Result<std::fs::File> {
    let path = path.with_extension("lock");
    let file = std::fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .with_context(|| format!("cannot open {}", path.display()))?;
    file.lock()
        .with_context(|| format!("cannot lock {}", path.display()))?;
    Ok(file)
}

/// Become the owner, or hand `msg` to the instance that already is.
pub fn claim(path: &Path, msg: &str) -> Result<Claim> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).ok();
    }
    let _lock = lock(path)?;
    let listener = match UnixListener::bind(path) {
        Ok(l) => l,
        Err(e) if e.kind() == ErrorKind::AddrInUse => {
            if let Some(reply) = send(path, msg)? {
                return Ok(Claim::Sent(reply));
            }
            // A socket file left by a crashed instance; anything else is not ours.
            let is_socket = std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_socket());
            if !is_socket {
                bail!("{} is in the way: it is not a socket", path.display());
            }
            let refused = UnixStream::connect(path).err().map(|e| e.kind());
            if !matches!(refused, Some(ErrorKind::ConnectionRefused | ErrorKind::NotFound)) {
                bail!("cannot reach the assistant at {}", path.display());
            }
            std::fs::remove_file(path).ok();
            UnixListener::bind(path).with_context(|| format!("cannot bind {}", path.display()))?
        }
        Err(e) => return Err(e).with_context(|| format!("cannot bind {}", path.display())),
    };
    let signals = Signals {
        phase: Arc::new(AtomicU8::new(Phase::Idle as u8)),
        level: Arc::new(AtomicI32::new(-1200)),
        ..Signals::default()
    };
    let sig = signals.clone();
    let closing = Arc::new(AtomicBool::new(false));
    let closing2 = closing.clone();
    let worker = std::thread::spawn(move || {
        for conn in listener.incoming() {
            if closing2.load(Ordering::SeqCst) {
                break;
            }
            let Ok(mut conn) = conn else { continue };
            let _ = conn.set_read_timeout(Some(Duration::from_secs(1)));
            let mut line = String::new();
            if BufReader::new(&conn).read_line(&mut line).is_err() {
                continue;
            }
            let reply = answer(line.trim(), &sig);
            let _ = writeln!(conn, "{reply}");
        }
    });
    Ok(Claim::Owner(Control {
        path: path.to_path_buf(),
        stop: signals.stop.clone(),
        signals,
        inode: std::fs::symlink_metadata(path).ok().map(|m| m.ino()),
        closing,
        worker: Some(worker),
    }))
}

fn answer(msg: &str, s: &Signals) -> String {
    let set = |f: &AtomicBool| f.store(true, Ordering::SeqCst);
    let reply = match (s.phase(), msg) {
        (Phase::Listening, "toggle" | "stop") => {
            set(&s.stop);
            "stopped"
        }
        (Phase::Listening, "dismiss") => {
            // Not `stop`: that ends a recording to be transcribed, this drops it.
            set(&s.dismiss);
            "dismissed"
        }
        (Phase::Working, "stop" | "cancel") => {
            set(&s.halted);
            set(&s.cancel);
            "cancelled"
        }
        (Phase::Working, "toggle" | "dismiss") => {
            set(&s.dismiss);
            set(&s.halted);
            set(&s.cancel);
            "dismissed"
        }
        // A close is final, and a No is not turned into a Yes by a click already on its way.
        (Phase::Confirming, "approve") if s.dismissed() => "dismissed",
        (Phase::Confirming, "approve") => {
            match s
                .answer
                .compare_exchange(0, 1, Ordering::SeqCst, Ordering::SeqCst)
            {
                Ok(_) | Err(1) => "approved",
                Err(_) => "rejected",
            }
        }
        (Phase::Confirming, "reject" | "stop" | "cancel") => {
            s.answer.store(2, Ordering::SeqCst);
            "rejected"
        }
        (Phase::Confirming, "toggle" | "dismiss") => {
            set(&s.dismiss);
            s.answer.store(2, Ordering::SeqCst);
            "dismissed"
        }
        (phase, "status") => {
            let name = match phase {
                Phase::Listening => "listening",
                Phase::Working => "working",
                Phase::Confirming => "confirming",
                Phase::Idle => "idle",
            };
            return format!("{name} {}", s.level.load(Ordering::Relaxed) / 10);
        }
        _ => "idle",
    };
    reply.to_string()
}

impl Control {
    /// Enter a phase; entering `Listening` clears any old stop request, entering
    /// `Working` an old cancel, entering `Confirming` an old answer. Entering the
    /// phase it is already in clears nothing: what the user pressed meanwhile was
    /// acknowledged and must count. Work goes on after a plan was confirmed, so that
    /// is no new work either.
    pub fn set(&self, p: Phase) {
        let from = self.signals.phase();
        match p {
            _ if p == from => {}
            Phase::Listening => self.stop.store(false, Ordering::SeqCst),
            Phase::Working if from == Phase::Confirming => {}
            Phase::Working => {
                self.signals.halted.store(false, Ordering::SeqCst);
                self.signals.cancel.store(false, Ordering::SeqCst);
            }
            Phase::Confirming => self.signals.answer.store(0, Ordering::SeqCst),
            Phase::Idle => {}
        }
        self.signals.phase.store(p as u8, Ordering::SeqCst);
    }

    /// The work starts again with more of the request: take back the cancel that
    /// ended the first try, but not a stop the user pressed.
    pub fn restart_work(&self) {
        self.signals.cancel.store(false, Ordering::SeqCst);
        if self.signals.halted() || self.signals.dismissed() {
            self.signals.cancel.store(true, Ordering::SeqCst);
        }
    }
}

impl Drop for Control {
    fn drop(&mut self) {
        // The worker still answers while we wait for the lock: its holder may be
        // another start that is talking to us.
        let _lock = lock(&self.path);
        self.closing.store(true, Ordering::SeqCst);
        // Wake the worker out of `accept`; without that it must not be waited for.
        let ours =
            self.inode.is_some() && std::fs::symlink_metadata(&self.path).ok().map(|m| m.ino()) == self.inode;
        let woken = ours && UnixStream::connect(&self.path).is_ok();
        if ours {
            std::fs::remove_file(&self.path).ok();
        }
        if let Some(w) = self.worker.take()
            && woken
        {
            let _ = w.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(name: &str) -> PathBuf {
        // Socket paths are limited to 108 bytes: use the runtime dir when there is one.
        let dir = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target"));
        let p = dir.join(format!("pcl-{name}-{}.sock", std::process::id()));
        std::fs::remove_file(&p).ok();
        p
    }

    #[test]
    fn second_instance_stops_the_first() {
        let p = path("toggle");
        let Claim::Owner(owner) = claim(&p, "toggle").unwrap() else {
            panic!("first claim must own")
        };
        owner.set(Phase::Listening);
        match claim(&p, "toggle").unwrap() {
            Claim::Sent(r) => assert_eq!(r, "stopped"),
            Claim::Owner(_) => panic!("second claim must not own"),
        }
        assert!(owner.stop.load(Ordering::SeqCst));
        // While working, stop cancels the work and the assistant stays.
        owner.set(Phase::Working);
        assert_eq!(send(&p, "status").unwrap().as_deref(), Some("working -120"));
        assert_eq!(send(&p, "stop").unwrap().as_deref(), Some("cancelled"));
        assert!(owner.signals.cancelled() && !owner.signals.dismissed());
        // The key again closes it.
        assert_eq!(send(&p, "toggle").unwrap().as_deref(), Some("dismissed"));
        assert!(owner.signals.dismissed());
        // Closed is closed: a Yes on its way does nothing any more.
        owner.set(Phase::Confirming);
        assert_eq!(send(&p, "approve").unwrap().as_deref(), Some("dismissed"));
        assert_eq!(owner.signals.take_answer(), None);
        drop(owner);
        // A plan is answered through the socket.
        let Claim::Owner(owner) = claim(&p, "toggle").unwrap() else {
            panic!("the socket is free again")
        };
        owner.set(Phase::Confirming);
        assert_eq!(send(&p, "approve").unwrap().as_deref(), Some("approved"));
        assert_eq!(owner.signals.take_answer(), Some(Answer::Approve));
        assert_eq!(owner.signals.take_answer(), None);
        assert_eq!(send(&p, "stop").unwrap().as_deref(), Some("rejected"));
        assert_eq!(owner.signals.take_answer(), Some(Answer::Reject));
        owner.set(Phase::Listening);
        assert_eq!(send(&p, "approve").unwrap().as_deref(), Some("idle"));
        assert!(!owner.stop.load(Ordering::SeqCst));
        owner.set(Phase::Working);
        assert!(!owner.signals.cancelled());
        drop(owner);
        assert!(!p.exists());
        assert_eq!(send(&p, "stop").unwrap(), None);
    }

    #[test]
    fn an_instance_that_dies_while_asked_counts_as_gone() {
        let p = path("dying");
        let listener = UnixListener::bind(&p).unwrap();
        let dying = std::thread::spawn(move || {
            let (conn, _) = listener.accept().unwrap();
            std::thread::sleep(Duration::from_millis(50));
            drop(conn); // the message was never read: the other side sees a reset
        });
        assert_eq!(send(&p, "status").unwrap(), None);
        dying.join().unwrap();
        std::fs::remove_file(&p).ok();
    }

    #[test]
    fn a_stale_socket_is_replaced() {
        let p = path("stale");
        drop(UnixListener::bind(&p).unwrap()); // leaves the file, nobody listening
        assert!(p.exists());
        assert!(matches!(claim(&p, "toggle").unwrap(), Claim::Owner(_)));
    }
}
