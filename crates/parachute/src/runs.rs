//! Stop for a task that no pill shows: `parachute run` in a terminal, or a task another agent
//! started over MCP. Each running task owns a small socket in `$XDG_RUNTIME_DIR/parachute/runs`;
//! `parachute stop`, the Stop key and the bar's menu send one line to every one of them.

use crate::shell::state;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

/// The socket of one running task. Dropped when the task is over.
pub struct Run {
    path: PathBuf,
    over: Arc<AtomicBool>,
}

impl Drop for Run {
    fn drop(&mut self) {
        self.over.store(true, Ordering::SeqCst);
        // Wakes the thread that waits for a connection, so it can end.
        let _ = UnixStream::connect(&self.path);
        let _ = std::fs::remove_file(&self.path);
    }
}

fn dir() -> PathBuf {
    state::runtime_dir().join("runs")
}

/// Let `cancel` be set from outside until the result is dropped. `None`: no socket could be
/// made; the task runs all the same.
pub fn stoppable(cancel: Arc<AtomicBool>) -> Option<Run> {
    match stoppable_in(&dir(), cancel) {
        Ok(run) => Some(run),
        Err(e) => {
            eprintln!("parachute: `parachute stop` cannot reach this task ({e}); Ctrl+C ends it");
            None
        }
    }
}

fn stoppable_in(dir: &Path, cancel: Arc<AtomicBool>) -> std::io::Result<Run> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    state::private_dir(dir)?;
    let n = NEXT.fetch_add(1, Ordering::SeqCst);
    let path = dir.join(format!("{}-{n}", std::process::id()));
    // Left by a process that had this number before.
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    let over = Arc::new(AtomicBool::new(false));
    let done = over.clone();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            if done.load(Ordering::SeqCst) {
                break;
            }
            let Ok(mut conn) = conn else { continue };
            let _ = conn.set_read_timeout(Some(Duration::from_millis(500)));
            let mut line = String::new();
            if BufReader::new(&conn).read_line(&mut line).is_ok() && line.trim() == "stop" {
                cancel.store(true, Ordering::SeqCst);
                let _ = writeln!(conn, "stopping");
            }
        }
    });
    Ok(Run { path, over })
}

/// Stop every running task. Returns how many there were.
pub fn stop_all() -> usize {
    stop_all_in(&dir())
}

fn stop_all_in(dir: &Path) -> usize {
    let mut stopped = 0;
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        match UnixStream::connect(entry.path()) {
            Ok(mut s) => {
                let _ = s.set_read_timeout(Some(Duration::from_secs(1)));
                let mut line = String::new();
                if writeln!(s, "stop").is_ok()
                    && BufReader::new(s).read_line(&mut line).is_ok()
                    && line.trim() == "stopping"
                {
                    stopped += 1;
                }
            }
            // Its process is gone.
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => {
                let _ = std::fs::remove_file(entry.path());
            }
            Err(_) => {}
        }
    }
    stopped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_running_task_is_stopped_and_dead_sockets_go() {
        // Socket paths are limited to 108 bytes.
        let base = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target"));
        let dir = base.join(format!("pcl-runs-{}", std::process::id()));
        let flags = [Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false))];
        let runs: Vec<Run> = flags
            .iter()
            .map(|f| stoppable_in(&dir, f.clone()).unwrap())
            .collect();
        drop(UnixListener::bind(dir.join("dead")).unwrap());
        // Another test that starts a program right now holds a copy of the socket until its exec.
        for _ in 0..200 {
            if UnixStream::connect(dir.join("dead")).is_err() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(stop_all_in(&dir), 2);
        assert!(flags.iter().all(|f| f.load(Ordering::SeqCst)));
        assert!(!dir.join("dead").exists());
        drop(runs);
        assert_eq!(stop_all_in(&dir), 0);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
