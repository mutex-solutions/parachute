//! One `parachute listen` at a time, controlled from a key binding.
//!
//! The first instance owns a Unix socket in `$XDG_RUNTIME_DIR`. A second
//! invocation connects instead and sends one line: `toggle` (stop the recording
//! if one is running) or `stop` (the release of a push-to-talk key). The owner
//! answers with one line: `stopped`, `busy` (it is working on a task) or `idle`.
//! The same shape as Omarchy's dictation adapters (`start|stop|toggle`).

use anyhow::{Context, Result};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::Duration;

/// What the owner is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Phase {
    Listening = 0,
    Working = 1,
    Idle = 2,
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

/// The owner side: holds the socket and the flags the listener loop reads.
pub struct Control {
    path: PathBuf,
    /// Set when a client asks to stop the current recording.
    pub stop: Arc<AtomicBool>,
    phase: Arc<AtomicU8>,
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
    writeln!(s, "{msg}")?;
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line)?;
    Ok(Some(line.trim().to_string()))
}

/// Become the owner, or hand `msg` to the instance that already is.
pub fn claim(path: &Path, msg: &str) -> Result<Claim> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).ok();
    }
    let listener = match UnixListener::bind(path) {
        Ok(l) => l,
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            if let Some(reply) = send(path, msg)? {
                return Ok(Claim::Sent(reply));
            }
            // A socket file left by a crashed instance.
            std::fs::remove_file(path).ok();
            UnixListener::bind(path).with_context(|| format!("cannot bind {}", path.display()))?
        }
        Err(e) => return Err(e).with_context(|| format!("cannot bind {}", path.display())),
    };
    let stop = Arc::new(AtomicBool::new(false));
    let phase = Arc::new(AtomicU8::new(Phase::Idle as u8));
    let (stop2, phase2) = (stop.clone(), phase.clone());
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut conn) = conn else { continue };
            let _ = conn.set_read_timeout(Some(Duration::from_secs(1)));
            let mut line = String::new();
            if BufReader::new(&conn).read_line(&mut line).is_err() {
                continue;
            }
            let reply = answer(line.trim(), &stop2, &phase2);
            let _ = writeln!(conn, "{reply}");
        }
    });
    Ok(Claim::Owner(Control {
        path: path.to_path_buf(),
        stop,
        phase,
    }))
}

fn answer(msg: &str, stop: &AtomicBool, phase: &AtomicU8) -> &'static str {
    let p = phase.load(Ordering::SeqCst);
    match msg {
        "toggle" | "stop" if p == Phase::Listening as u8 => {
            stop.store(true, Ordering::SeqCst);
            "stopped"
        }
        "toggle" | "stop" | "status" if p == Phase::Working as u8 => "busy",
        "status" if p == Phase::Listening as u8 => "listening",
        _ => "idle",
    }
}

impl Control {
    /// Enter a phase; entering `Listening` clears any old stop request.
    pub fn set(&self, p: Phase) {
        if p == Phase::Listening {
            self.stop.store(false, Ordering::SeqCst);
        }
        self.phase.store(p as u8, Ordering::SeqCst);
    }
}

impl Drop for Control {
    fn drop(&mut self) {
        std::fs::remove_file(&self.path).ok();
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
        owner.set(Phase::Working);
        assert_eq!(send(&p, "stop").unwrap().as_deref(), Some("busy"));
        owner.set(Phase::Listening);
        assert!(!owner.stop.load(Ordering::SeqCst));
        drop(owner);
        assert!(!p.exists());
        assert_eq!(send(&p, "stop").unwrap(), None);
    }

    #[test]
    fn a_stale_socket_is_replaced() {
        let p = path("stale");
        drop(UnixListener::bind(&p).unwrap()); // leaves the file, nobody listening
        assert!(p.exists());
        assert!(matches!(claim(&p, "toggle").unwrap(), Claim::Owner(_)));
    }
}
