//! Waiting for a launched app's window (Hyprland).
//!
//! `open` used to return as soon as the process was started. The planner then had to guess a
//! wait ("until the window is not the terminal", "until something named Calculator exists"),
//! and a wrong guess cost its whole timeout (8 s) or a wasted model call on a screen that
//! still showed the old window. The compositor knows exactly when the new window is mapped
//! and focused, so the step waits for that instead and ends the moment it happens.
use crate::hypr;
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

/// The longest an `open` waits for the app's window. A cold LibreOffice needs about 3 s.
pub const LAUNCH_WAIT: Duration = Duration::from_millis(6000);
/// After the window is focused: a breath before the first read of the screen.
const SETTLE: Duration = Duration::from_millis(60);
/// How long a launched app that joined the accessibility bus gets to publish its window's tree.
pub const TREE_WAIT: Duration = Duration::from_millis(2500);
/// How long to look for the app on the accessibility bus before taking it as one without a tree.
pub const TREE_GRACE: Duration = Duration::from_millis(300);
const POLL: Duration = Duration::from_millis(40);

/// The windows that were open before a launch.
pub struct Before {
    addresses: BTreeSet<String>,
    active: Option<String>,
    on: bool,
}

/// What the compositor shows now, reduced to what [`decide`] needs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Seen {
    pub addresses: BTreeSet<String>,
    pub active: Option<String>,
}

/// True when the launched app is in front: the focused window is one that was not there before,
/// or (an app that reuses its window, e.g. a second "open Files" on a single-instance app) the
/// focus moved to another window than the one the launch started from.
pub fn decide(before: &Seen, now: &Seen) -> bool {
    match &now.active {
        Some(a) => !before.addresses.contains(a) || before.active.as_ref().is_some_and(|b| b != a),
        None => false,
    }
}

fn seen() -> Seen {
    Seen {
        addresses: hypr::clients().into_iter().map(|w| w.address).collect(),
        active: hypr::active_window().map(|w| w.address),
    }
}

impl Before {
    /// Remember the open windows. Off Hyprland nothing is remembered and [`Before::wait`] returns at once.
    pub fn now() -> Self {
        if !hypr::detected() {
            return Self {
                addresses: BTreeSet::new(),
                active: None,
                on: false,
            };
        }
        let s = seen();
        Self {
            addresses: s.addresses,
            active: s.active,
            on: true,
        }
    }

    /// Wait until the launched app's window is focused, at most `limit`. Returns a note for the
    /// action log, or `None` where the compositor cannot be asked.
    pub fn wait(&self, events: Option<&hypr::Events>, limit: Duration) -> Option<String> {
        if !self.on {
            return None;
        }
        let before = Seen {
            addresses: self.addresses.clone(),
            active: self.active.clone(),
        };
        let start = Instant::now();
        loop {
            if decide(&before, &seen()) {
                std::thread::sleep(SETTLE);
                return Some(format!(
                    "window in front after {} ms",
                    start.elapsed().as_millis()
                ));
            }
            let left = limit.saturating_sub(start.elapsed());
            if left.is_zero() {
                return Some(format!("no new window after {} ms", limit.as_millis()));
            }
            // A window event wakes the wait early; without the event socket this is a short poll.
            match events {
                Some(ev) => {
                    ev.wait(POLL.min(left));
                }
                None => std::thread::sleep(POLL.min(left)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(addresses: &[&str], active: Option<&str>) -> Seen {
        Seen {
            addresses: addresses.iter().map(|a| a.to_string()).collect(),
            active: active.map(String::from),
        }
    }

    #[test]
    fn a_new_focused_window_ends_the_wait() {
        let before = seen(&["a"], Some("a"));
        assert!(!decide(&before, &seen(&["a"], Some("a"))));
        // Mapped but not focused yet: keep waiting.
        assert!(!decide(&before, &seen(&["a", "b"], Some("a"))));
        assert!(decide(&before, &seen(&["a", "b"], Some("b"))));
    }

    #[test]
    fn an_empty_workspace_waits_for_the_first_window() {
        let before = seen(&["a"], None);
        assert!(!decide(&before, &seen(&["a"], None)));
        assert!(decide(&before, &seen(&["a", "b"], Some("b"))));
    }

    #[test]
    fn a_reused_window_counts_when_focus_moves_to_it() {
        let before = seen(&["a", "files"], Some("a"));
        assert!(decide(&before, &seen(&["a", "files"], Some("files"))));
        // From an empty workspace the focus landing on an old window is no proof of a launch.
        let before = seen(&["a"], None);
        assert!(!decide(&before, &seen(&["a"], Some("a"))));
    }
}
