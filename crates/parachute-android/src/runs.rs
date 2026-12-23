//! The task in flight inside the app, and the user's Stop for it. The app picks the ids, one per task and
//! never twice, and may send Stop from another thread before the core has started on the task.
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// At most one running task. A Stop that comes before its task is kept until the task starts.
#[derive(Default)]
pub struct Runs {
    running: Option<(i64, Arc<AtomicBool>)>,
    stopped_early: Option<i64>,
}

impl Runs {
    /// Nothing running, nothing stopped.
    pub const fn new() -> Self {
        Self {
            running: None,
            stopped_early: None,
        }
    }

    /// Task `id` starts: its stop flag, already set when its Stop came first.
    pub fn start(&mut self, id: i64) -> Arc<AtomicBool> {
        let cancel = Arc::new(AtomicBool::new(self.stopped_early.take() == Some(id)));
        self.running = Some((id, Arc::clone(&cancel)));
        cancel
    }

    /// The user's Stop for task `id`.
    pub fn cancel(&mut self, id: i64) {
        match &self.running {
            Some((running, cancel)) if *running == id => cancel.store(true, Ordering::Relaxed),
            _ => self.stopped_early = Some(id),
        }
    }

    /// The running task ended.
    pub fn end(&mut self) {
        self.running = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stop_that_comes_before_the_core_has_the_task_still_stops_it() {
        let mut runs = Runs::new();
        runs.cancel(1);
        assert!(runs.start(1).load(Ordering::Relaxed));
        runs.end();
        // The next task is another one: the old Stop is not for it.
        assert!(!runs.start(2).load(Ordering::Relaxed));
    }

    #[test]
    fn a_stop_reaches_the_running_task_only() {
        let mut runs = Runs::new();
        let two = runs.start(2);
        runs.cancel(1); // Late, for a task that is over.
        assert!(!two.load(Ordering::Relaxed));
        runs.cancel(2);
        assert!(two.load(Ordering::Relaxed));
        runs.end();
        assert!(!runs.start(3).load(Ordering::Relaxed));
    }
}
