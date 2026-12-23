//! Waiting for a launched app's window (Hyprland).
//!
//! `open` used to return as soon as the process was started. The planner then had to guess a
//! wait ("until the window is not the terminal", "until something named Calculator exists"),
//! and a wrong guess cost its whole timeout (8 s) or a wasted model call on a screen that
//! still showed the old window. The compositor knows exactly when the new window is mapped
//! and focused, so the step waits for that instead and ends the moment it happens.
use crate::hypr;
use crate::launch::Launched;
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
/// How long an app that is in front already gets to open another window.
const REUSE_WAIT: Duration = Duration::from_millis(1500);
const POLL: Duration = Duration::from_millis(40);

/// How long the app may still show a window after its launcher ended with an error.
const AFTER_ERROR: Duration = Duration::from_millis(1000);

/// The windows that were open before a launch; `None` where the compositor could not say.
pub struct Before(Option<Seen>);

/// What the compositor shows, reduced to what [`decide`] needs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Seen {
    pub addresses: BTreeSet<String>,
    pub active: Option<Front>,
}

/// The focused window.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Front {
    pub address: String,
    pub class: String,
    pub title: String,
}

/// How a wait for the app's window ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Its window is in front, after this many milliseconds.
    InFront(u128),
    /// The app was in front already and still is.
    StillInFront,
    /// No window of it came to the front.
    Nothing { launcher_failed: bool },
    /// The compositor cannot be asked.
    Unsupported,
}

/// True when the launched app is in front: the focused window is one that was not there before,
/// or (an app that reuses its window, e.g. a second "open Files" on a single-instance app) the
/// focus moved to an old window that is the app's. Focus on any other old window is the user's
/// doing and says nothing about the launch.
pub fn decide(before: &Seen, now: &Seen, app: &Launched) -> bool {
    let Some(front) = &now.active else { return false };
    if !before.addresses.contains(&front.address) {
        return true;
    }
    before.active.as_ref().map(|b| &b.address) != Some(&front.address) && app.owns(&front.class, &front.title)
}

/// `None` when either question got no answer: an unreadable list is not an empty desktop.
fn seen(limit: Duration) -> Option<Seen> {
    let end = Instant::now() + limit;
    let clients = hypr::clients_within(limit).ok()?;
    let active = hypr::active_within(end.saturating_duration_since(Instant::now())).ok()?;
    Some(Seen {
        addresses: clients.into_iter().map(|w| w.address).collect(),
        active: active.map(|w| Front {
            address: w.address,
            class: w.class,
            title: w.title,
        }),
    })
}

impl Before {
    /// Remember the open windows. Off Hyprland nothing is remembered and [`Before::wait`] returns at once.
    pub fn now() -> Self {
        Self(
            hypr::detected()
                .then(|| seen(Duration::from_millis(1000)))
                .flatten(),
        )
    }

    /// Wait until the launched app's window is focused, at most `limit`.
    pub fn wait(&self, events: Option<&hypr::Events>, app: &Launched, limit: Duration) -> Outcome {
        let Some(before) = &self.0 else {
            return Outcome::Unsupported;
        };
        let start = Instant::now();
        let mut end = start + limit;
        let mut launcher_failed = false;
        let left = |end: Instant| end.saturating_duration_since(Instant::now());
        loop {
            let there = |now: Option<Seen>| now.filter(|n| decide(before, n, app)).and_then(|n| n.active);
            if let Some(front) = there(seen(left(end))) {
                // A window that only flashed up is not the one to work in: it must still be there.
                std::thread::sleep(SETTLE.min(left(end)));
                if there(seen(left(end))).is_some_and(|f| f.address == front.address) {
                    return Outcome::InFront(start.elapsed().as_millis());
                }
            }
            if !launcher_failed && app.ended.as_ref().is_some_and(|e| e.try_recv() == Ok(false)) {
                launcher_failed = true;
                end = end.min(Instant::now() + AFTER_ERROR);
            }
            // An app that was in front before and only reused its window looks like no change.
            let same_app = before
                .active
                .as_ref()
                .is_some_and(|f| app.owns(&f.class, &f.title));
            if same_app && !launcher_failed && start.elapsed() >= REUSE_WAIT {
                return Outcome::StillInFront;
            }
            if left(end).is_zero() {
                return Outcome::Nothing { launcher_failed };
            }
            // A window event wakes the wait early; without the event socket this is a short poll.
            let pause = POLL.min(left(end));
            match events {
                Some(ev) => {
                    ev.wait(pause);
                }
                None => std::thread::sleep(pause),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> Launched {
        Launched {
            note: "files".into(),
            name: "Files".into(),
            known_as: vec!["files".into()],
            ended: None,
        }
    }

    /// Windows are named by class; the address is the same word.
    fn seen(addresses: &[&str], active: Option<&str>) -> Seen {
        Seen {
            addresses: addresses.iter().map(|a| a.to_string()).collect(),
            active: active.map(|a| Front {
                address: a.into(),
                class: a.into(),
                title: String::new(),
            }),
        }
    }
    fn decide(before: &Seen, now: &Seen) -> bool {
        super::decide(before, now, &app())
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

    /// hunt-linux-astra #33, hunt-linux-fable #20: focus on another app's old window is no launch.
    #[test]
    fn a_reused_window_counts_only_if_it_is_the_apps() {
        let before = seen(&["a", "files", "chat"], Some("a"));
        assert!(decide(&before, &seen(&["a", "files", "chat"], Some("files"))));
        assert!(!decide(&before, &seen(&["a", "files", "chat"], Some("chat"))));
        let before = seen(&["a"], None);
        assert!(!decide(&before, &seen(&["a"], Some("a"))));
    }
}
