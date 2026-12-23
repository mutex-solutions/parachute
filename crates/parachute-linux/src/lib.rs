//! Linux backend for Parachute.
pub mod atspi;
pub mod atspi_verify;
pub mod child;
pub mod hypr;
pub mod hypr_lua;
pub mod input;
pub mod launch;
pub mod launch_wait;
pub mod mutter;
pub mod term_context;
pub mod terminal;
pub mod vkbd;

use anyhow::Result;
use parachute_core::{Action, Backend, DispatchError, Effect, Ui};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub use atspi::Atspi;

/// One line per effect, for the action log and for `--verbose`.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Logged {
    pub at_ms: u64,
    pub effect: String,
    pub ok: bool,
    pub note: String,
}

pub struct LinuxBackend {
    rt: tokio::runtime::Runtime,
    atspi: Atspi,
    keyboard: Option<input::Keyboard>,
    keyboard_error: Option<String>,
    mutter: Option<mutter::MutterKeys>,
    mutter_tried: bool,
    start: Instant,
    clock: std::cell::Cell<u64>,
    ui: Ui,
    /// Restrict the view to this app (name substring). None = the active window.
    pub app: Option<String>,
    pub app_name: Option<String>,
    files: Vec<String>,
    pub log: Vec<Logged>,
    pub dry_run: bool,
    /// The user's Stop. Checked between the keys of a long text; steps not yet started are held
    /// back by the caller.
    /// Command lines sent to the agent's terminal, to tell them from output.
    typed: Vec<String>,
    /// Hyprland's event socket: wakes `advance` early when windows change.
    events: Option<hypr::Events>,
    /// Called just before each effect is delivered, so a viewer (the overlay) can show where
    /// the agent acts. Not called in a dry run.
    pub on_effect: Option<EffectHook>,
    /// The user's Stop, asked while a text is being typed.
    cancel: Option<Arc<AtomicBool>>,
}

/// A callback for [`LinuxBackend::on_effect`].
pub type EffectHook = Box<dyn FnMut(&EffectNote)>;

/// What the backend is about to do, for an on-screen viewer.
#[derive(Debug, Clone, PartialEq)]
pub struct EffectNote {
    /// The log's description of the effect, e.g. `click "Documents"`.
    pub label: String,
    pub kind: EffectKind,
    /// The target's rectangle `[x, y, w, h]` in global logical pixels, when it is known.
    pub rect: Option<[i32; 4]>,
    /// The chord of a key effect.
    pub chord: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectKind {
    Click,
    Focus,
    Type,
    Key,
    Other,
}

fn expand(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME")
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(path)
}

/// Was `path` created, written or moved there at or after `since`? By the change time: a copy or a
/// download may keep an old modification time.
fn changed_since(path: &std::path::Path, since: std::time::SystemTime) -> bool {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path).is_ok_and(|m| {
        let (Ok(secs), Ok(nanos)) = (u64::try_from(m.ctime()), u32::try_from(m.ctime_nsec())) else {
            return false;
        };
        std::time::UNIX_EPOCH + std::time::Duration::new(secs, nanos) >= since
    })
}

/// Why an effect failed: what the runtime may conclude, and a note for the log.
type Failure = (DispatchError, String);

fn failure(e: atspi::Failed) -> Failure {
    match e {
        atspi::Failed::Refused(why) => (DispatchError::Denied, why),
        atspi::Failed::Unanswered(why) => (DispatchError::Indeterminate, why),
    }
}

/// How keys reach the desktop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Route {
    Uinput,
    Mutter,
    Atspi,
}

impl Route {
    fn note(self) -> &'static str {
        match self {
            Self::Uinput => "uinput",
            Self::Mutter => "gnome remote desktop",
            Self::Atspi => "at-spi key event (uinput unavailable)",
        }
    }
}

impl LinuxBackend {
    /// Tell the viewer what is about to happen. Costs one bounds read, and only when someone listens.
    fn note_effect(&mut self, effect: &Effect, desc: &str) {
        if self.on_effect.is_none() {
            return;
        }
        let (kind, rect, chord) = match effect {
            Effect::Act { id, action, .. } => {
                let rect = self
                    .atspi
                    .resolve(*id)
                    .cloned()
                    .and_then(|obj| {
                        // Only decoration: never let a slow app hold up the step for it.
                        let read = async {
                            tokio::time::timeout(Duration::from_millis(200), self.atspi.extents(&obj)).await
                        };
                        self.rt.block_on(read).ok().flatten()
                    })
                    .filter(|(_, _, w, h)| *w > 0 && *h > 0)
                    .and_then(|(x, y, w, h)| {
                        // Bounds are window-relative; Hyprland knows where the window is.
                        let at = hypr::active_within(Duration::from_millis(200)).ok()??.at?;
                        Some([at[0].checked_add(x)?, at[1].checked_add(y)?, w, h])
                    });
                let kind = match action {
                    Action::Click | Action::LongClick => EffectKind::Click,
                    Action::Focus => EffectKind::Focus,
                    Action::SetValue(_) => EffectKind::Type,
                };
                (kind, rect, None)
            }
            Effect::Key { chord, .. } => (EffectKind::Key, None, Some(chord.clone())),
            Effect::Type { .. } => (EffectKind::Type, None, None),
            _ => (EffectKind::Other, None, None),
        };
        if let Some(f) = &mut self.on_effect {
            f(&EffectNote {
                label: desc.to_string(),
                kind,
                rect,
                chord,
            });
        }
    }

    pub fn new(app: Option<String>) -> Result<Self> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let mut atspi = rt.block_on(Atspi::connect())?;
        if let Some(ms) = std::env::var("PARACHUTE_TREE_DEADLINE_MS")
            .ok()
            .and_then(|v| v.parse().ok())
        {
            atspi.deadline = Duration::from_millis(ms);
        }
        if let Some(n) = std::env::var("PARACHUTE_MAX_NODES")
            .ok()
            .and_then(|v| v.parse().ok())
        {
            atspi.max_nodes = n;
        }
        let mut b = Self {
            rt,
            atspi,
            keyboard: None,
            keyboard_error: None,
            mutter: None,
            mutter_tried: false,
            start: Instant::now(),
            clock: std::cell::Cell::new(0),
            ui: Ui::default(),
            app,
            app_name: None,
            files: Vec::new(),
            log: Vec::new(),
            dry_run: false,
            typed: Vec::new(),
            events: hypr::Events::open(),
            on_effect: None,
            cancel: None,
        };
        b.refresh();
        Ok(b)
    }

    pub fn watch_files(&mut self, files: Vec<String>) {
        self.files = files;
        self.refresh();
    }

    pub fn ui(&self) -> &Ui {
        &self.ui
    }

    /// Set the runtime's clock to the real time.
    fn catch_up(&self) {
        self.clock.set(self.clock.get().max(self.real_ms()));
    }

    fn real_ms(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }

    pub fn windows(&self) -> Result<Vec<(String, String, BTreeSet<String>)>> {
        Ok(self
            .rt
            .block_on(self.atspi.windows())?
            .into_iter()
            .map(|(a, t, s, _)| (a, t, s))
            .collect())
    }

    fn keyboard(&mut self) -> Option<&mut input::Keyboard> {
        if self.keyboard.is_none() && self.keyboard_error.is_none() {
            match input::Keyboard::open() {
                Ok(k) => self.keyboard = Some(k),
                Err(e) => self.keyboard_error = Some(format!("{e:#}")),
            }
        }
        self.keyboard.as_mut()
    }

    pub fn keyboard_status(&mut self) -> Result<(), String> {
        if self.keyboard().is_some() {
            Ok(())
        } else {
            Err(self.keyboard_error.clone().unwrap_or_default())
        }
    }

    fn mutter(&mut self) -> bool {
        if !self.mutter_tried {
            self.mutter_tried = true;
            self.mutter = self.rt.block_on(mutter::MutterKeys::open()).ok();
        }
        self.mutter.is_some()
    }

    /// Which keyboard route works here: "uinput", "gnome" or an error.
    pub fn key_route(&mut self) -> Result<&'static str, String> {
        if self.keyboard().is_some() {
            return Ok("uinput");
        }
        if self.mutter() {
            return Ok("gnome remote desktop");
        }
        Err(self.keyboard_error.clone().unwrap_or_default())
    }

    /// The keyboard to use. Opening one takes a moment, so this comes before any check of the
    /// window in front.
    fn route(&mut self) -> Route {
        if self.keyboard().is_some() {
            Route::Uinput
        } else if self.mutter() {
            Route::Mutter
        } else {
            Route::Atspi
        }
    }

    fn key(&mut self, route: Route, key: evdev::KeyCode, down: bool) -> Result<()> {
        match (route, &mut self.keyboard, &self.mutter) {
            (Route::Uinput, Some(k), _) => k.key(key, down),
            (Route::Mutter, _, Some(m)) => self.rt.block_on(async {
                m.key(key.0, down).await?;
                tokio::time::sleep(Duration::from_millis(3)).await;
                Ok(())
            }),
            _ => self.rt.block_on(self.atspi.key(key.0, down)),
        }
    }

    /// Press the keys together and release them. What was pressed is released also after an
    /// error, or the user would be left with a stuck Ctrl.
    fn stroke(&mut self, route: Route, keys: &[evdev::KeyCode]) -> Result<()> {
        let mut result = Ok(());
        let mut held = 0;
        for k in keys {
            held += 1;
            result = self.key(route, *k, true);
            if result.is_err() {
                break;
            }
        }
        for k in keys[..held].iter().rev() {
            let released = self.key(route, *k, false);
            result = result.and(released);
        }
        result
    }

    /// The window of the last look is in front now. Returns its address, if it has one.
    fn front(&self) -> Result<Option<String>, Failure> {
        self.rt
            .block_on(self.atspi.check_front())
            .map_err(|e| (DispatchError::Stale, format!("{e:#}")))
    }

    /// Before part `n` of `of` of a longer input: go on only if the user has not pressed Stop and
    /// `address` is still the window in front. Keys go wherever the focus is.
    fn may_go_on(&self, address: &Option<String>, n: usize, of: usize) -> Result<(), Failure> {
        let sent = |e: DispatchError| if n == 0 { e } else { DispatchError::Indeterminate };
        if self.cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err((sent(DispatchError::Denied), format!("stopped after {n} of {of}")));
        }
        // The first one was checked when `address` was found.
        if n == 0 {
            return Ok(());
        }
        let moved = match address {
            Some(a) => match hypr::active_within(Duration::from_millis(500)) {
                Ok(Some(w)) if w.address == *a => None,
                Ok(_) => Some("another window came to the front".to_string()),
                Err(e) => Some(format!("cannot tell which window is in front: {e:#}")),
            },
            None => self.front().err().map(|(_, why)| why),
        };
        match moved {
            None => Ok(()),
            Some(why) => Err((sent(DispatchError::Stale), format!("{why} after {n} of {of}"))),
        }
    }

    /// Send key strokes to the window of the last look, and to no other.
    fn send(&mut self, strokes: &[Vec<evdev::KeyCode>]) -> Result<String, Failure> {
        let route = self.route();
        let address = self.front()?;
        for (n, keys) in strokes.iter().enumerate() {
            self.may_go_on(&address, n, strokes.len())?;
            if let Err(e) = self.stroke(route, keys) {
                if route == Route::Mutter {
                    // GNOME ends the session when the user does; ask for a new one next time.
                    (self.mutter, self.mutter_tried) = (None, false);
                }
                return Err((DispatchError::Indeterminate, format!("{e:#}")));
            }
        }
        Ok(route.note().into())
    }

    fn press(&mut self, chord: &str) -> Result<String, Failure> {
        // Nothing is sent for a key that does not exist.
        let keys = input::parse_chord(chord).map_err(|e| (DispatchError::Denied, format!("{e:#}")))?;
        self.send(&[keys])
    }

    /// Type through the keyboard. `None` if there is no way to type this text with keys.
    fn type_keys(&mut self, text: &str) -> Option<Result<String, Failure>> {
        let strokes: Option<Vec<_>> = text.chars().map(input::stroke).collect();
        match (strokes, self.route()) {
            (Some(strokes), Route::Uinput | Route::Mutter) => Some(self.send(&strokes)),
            (None, _) if vkbd::available() => Some(self.type_any(text)),
            _ => None,
        }
    }

    /// Any character, through a Wayland keyboard with a keymap of its own.
    fn type_any(&mut self, text: &str) -> Result<String, Failure> {
        let address = self.front()?;
        let total = text.chars().count();
        let sent = std::cell::Cell::new(0);
        let stopped = std::cell::RefCell::new(None);
        let stop = || match self.may_go_on(&address, sent.get(), total) {
            Ok(()) => {
                sent.set(sent.get() + 1);
                false
            }
            Err(why) => {
                *stopped.borrow_mut() = Some(why);
                true
            }
        };
        let typed = vkbd::type_text(text, &stop);
        if let Some(why) = stopped.into_inner() {
            return Err(why);
        }
        typed.map_err(|e| {
            let why = if sent.get() == 0 {
                DispatchError::Denied
            } else {
                DispatchError::Indeterminate
            };
            (why, format!("{e:#} (after {} of {total})", sent.get()))
        })?;
        Ok("Wayland virtual keyboard".into())
    }

    fn type_text(&mut self, text: &str) -> Result<String, Failure> {
        let refused = match self.type_keys(text) {
            Some(Err((DispatchError::Denied, why))) if self.cancel_requested() => {
                return Err((DispatchError::Denied, why));
            }
            Some(Err((DispatchError::Denied, why))) => why,
            Some(r) => return r,
            None => "the keyboard cannot type this text".to_string(),
        };
        // Fall back to inserting at the caret of the focused editable node.
        let focus = self.ui.focus.and_then(|id| self.atspi.resolve(id).cloned());
        let Some(obj) = focus else {
            return Err((
                DispatchError::Denied,
                format!("{refused}, and no text field has the focus"),
            ));
        };
        if !self.rt.block_on(self.atspi.has_focus(&obj)) {
            return Err((DispatchError::Stale, "the focus moved".into()));
        }
        self.rt
            .block_on(self.atspi.insert_text(&obj, text))
            .map_err(failure)?;
        Ok("inserted with EditableText".into())
    }

    fn cancel_requested(&self) -> bool {
        self.cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed))
    }

    /// Replace the text of a field that does not take `SetTextContents`, for the reason `why`.
    fn replace_by_hand(
        &mut self,
        id: u64,
        obj: &atspi::ObjRef,
        text: &str,
        why: &str,
    ) -> Result<String, Failure> {
        let denied = |m: String| (DispatchError::Denied, m);
        let many_lines = |n: &parachute_core::Node| n.id == id && n.states.contains("multi_line");
        let lines_ok = self.ui.nodes.iter().any(many_lines);
        // As keys these are no text: Tab goes to the next field, Enter submits the form.
        if text.chars().any(|c| c.is_control() && !(c == '\n' && lines_ok)) {
            return Err(denied(format!(
                "{why}; a line break or tab in the text would act as a key"
            )));
        }
        let by_keys = match self.route() {
            Route::Atspi => false,
            _ => input::can_type(text) || vkbd::available(),
        };
        if !by_keys {
            self.rt
                .block_on(self.atspi.replace_text(obj, text))
                .map_err(failure)?;
            return Ok(format!("{why}; replaced with EditableText"));
        }
        self.rt.block_on(self.atspi.focus_input(obj)).map_err(|e| {
            let (e, note) = failure(e);
            (e, format!("{why}; {note}"))
        })?;
        self.press("Ctrl+A")?;
        let how = if text.is_empty() {
            self.press("Delete")
        } else {
            self.type_keys(text)
                .unwrap_or_else(|| Err(denied("the keyboard cannot type this text".into())))
        };
        // The old text is selected by now, so whatever stopped it is not "nothing happened".
        let how = how.map_err(|(_, m)| (DispatchError::Indeterminate, m))?;
        Ok(format!("{why}; focus + select all + {how}"))
    }

    /// The bus names of the apps on the accessibility bus.
    fn a11y_apps(&self) -> BTreeSet<String> {
        self.rt
            .block_on(async { tokio::time::timeout(Duration::from_millis(500), self.atspi.apps()).await })
            .ok()
            .and_then(Result::ok)
            .map(|apps| apps.into_iter().map(|(_, o)| o.bus).collect())
            .unwrap_or_default()
    }

    /// After a launched window came to the front: wait until its accessibility tree can be read.
    ///
    /// A window is mapped a few hundred milliseconds before its app publishes the tree. A look
    /// in between shows an empty window under the compositor's class name ("libreoffice-writer")
    /// instead of the app's own id ("soffice"), and a plan made from that fails on its first
    /// step. An app that never joins the accessibility bus (a terminal, Files on Omarchy) is
    /// given up on after [`launch_wait::TREE_GRACE`]; one that joined gets [`launch_wait::TREE_WAIT`].
    /// Returns how long the tree took, or `None` if there is none to read.
    fn wait_for_tree(&mut self, apps_before: &BTreeSet<String>) -> Option<u128> {
        let start = Instant::now();
        let mut joined = false;
        loop {
            self.refresh();
            if !self.ui.nodes.is_empty() {
                return Some(start.elapsed().as_millis());
            }
            joined = joined
                || self.a11y_apps().difference(apps_before).next().is_some()
                || self.front_app_joined();
            let limit = if joined {
                launch_wait::TREE_WAIT
            } else {
                launch_wait::TREE_GRACE
            };
            if start.elapsed() >= limit {
                return None;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
    }

    /// The app of the window in front is on the accessibility bus, perhaps since before the
    /// launch (an app that runs on without a window).
    fn front_app_joined(&self) -> bool {
        let Ok(Some(w)) = hypr::active_within(Duration::from_millis(500)) else {
            return false;
        };
        let known =
            async { tokio::time::timeout(Duration::from_millis(500), self.atspi.knows_pid(w.pid)).await };
        self.rt.block_on(known).unwrap_or(false)
    }

    fn run_effect(&mut self, effect: &Effect) -> Result<String, Failure> {
        let stale = |m: &str| (DispatchError::Stale, m.to_string());
        match effect {
            Effect::Act { window, id, action } => {
                if !self.ui.in_window(window) {
                    return Err(stale("window changed"));
                }
                let obj = self
                    .atspi
                    .resolve(*id)
                    .cloned()
                    .ok_or_else(|| stale("node gone"))?;
                let node = self.ui.nodes.iter().find(|n| n.id == *id);
                let input = node.ok_or_else(|| stale("node no longer shown"))?.role == "input";
                // Showing the marker took a moment. (With an app chosen by name, its window may
                // well be in the background.)
                if self.app.is_none() {
                    self.front()?;
                }
                match action {
                    Action::Click if input => self
                        .rt
                        .block_on(self.atspi.click_input(&obj))
                        .map(|()| "focused the field".to_string())
                        .map_err(failure),
                    Action::Click => self
                        .rt
                        .block_on(self.atspi.do_click(&obj))
                        .map(|()| "DoAction".to_string())
                        .map_err(failure),
                    // A desktop has no press-and-hold; say what to do instead, so the planner changes course.
                    Action::LongClick => Err((
                        DispatchError::Denied,
                        "long_click is for touch screens; on a desktop click the item to select it, then use a shortcut (F2 renames, Delete removes, Shift+F10 opens its menu)".into(),
                    )),
                    Action::Focus => {
                        let done = if input {
                            self.rt.block_on(self.atspi.focus_input(&obj))
                        } else {
                            self.rt.block_on(self.atspi.grab_focus(&obj))
                        };
                        done.map(|()| "GrabFocus".to_string()).map_err(failure)
                    }
                    Action::SetValue(text) => {
                        use atspi_verify::Outcome;
                        let why = match self.rt.block_on(self.atspi.set_text_verified(&obj, text)) {
                            Ok(Outcome::Verified) => return Ok("SetTextContents, read back".to_string()),
                            Ok(Outcome::PasswordUnverifiable) => {
                                return Ok("SetTextContents (password, not read back)".to_string());
                            }
                            Ok(o @ (Outcome::ReadbackFailed | Outcome::ReadbackTimedOut)) => {
                                return Ok(format!("SetTextContents ({o:?}, not verified)"));
                            }
                            Ok(Outcome::MismatchAfterDeadline) => {
                                "SetTextContents did not take within 1 s".to_string()
                            }
                            Err(atspi::Failed::Refused(why)) => why,
                            Err(e) => return Err(failure(e)),
                        };
                        // No EditableText, or it did not take: focus, select all, type.
                        self.replace_by_hand(*id, &obj, text, &why)
                    }
                }
            }
            Effect::Key { window, chord } => {
                if !self.ui.in_window(window) {
                    return Err(stale("window changed"));
                }
                self.press(chord)
            }
            Effect::Type { window, text } => {
                if !self.ui.in_window(window) {
                    return Err(stale("window changed"));
                }
                self.type_text(text)
            }
            Effect::Open(target) => {
                use launch_wait::Outcome;
                let before = launch_wait::Before::now();
                let apps_before = self.a11y_apps();
                let app = launch::open(target).map_err(|e| (DispatchError::Denied, format!("{e:#}")))?;
                let (id, name) = (&app.note, &app.name);
                // The step ends when the app's window is in front, so the next step (or the next
                // look at the screen) meets the app, not the desktop it was started from.
                let note = match before.wait(self.events.as_ref(), &app, launch_wait::LAUNCH_WAIT) {
                    Outcome::Unsupported => return Ok(format!("launched {id}")),
                    Outcome::InFront(ms) => format!("window in front after {ms} ms"),
                    Outcome::StillInFront => "its window was in front already".to_string(),
                    Outcome::Nothing {
                        launcher_failed: true,
                    } => {
                        return Err((DispatchError::Denied, format!("{id} could not be started")));
                    }
                    Outcome::Nothing { .. } => {
                        let waited = launch_wait::LAUNCH_WAIT.as_millis();
                        return Err((
                            DispatchError::Indeterminate,
                            format!(
                                "launched {id}, but no window of {name} came to the front within {waited} ms"
                            ),
                        ));
                    }
                };
                Ok(match self.wait_for_tree(&apps_before) {
                    Some(ms) => format!("launched {id}; {note}, readable {ms} ms later"),
                    None => format!("launched {id}; {note}"),
                })
            }
            Effect::Switch(target) => switch_to(target)
                .map(|w| format!("switched to {w}"))
                .map_err(|e| (DispatchError::Denied, format!("{e:#}"))),
            Effect::Call(name) => Err((DispatchError::Denied, format!("unknown skill {name}"))),
            Effect::Shell(cmd) => {
                self.typed.push(cmd.clone());
                terminal::run(cmd)
                    .map(|_| "sent to the parachute tmux session".to_string())
                    .map_err(|e| (DispatchError::Denied, format!("{e:#}")))
            }
        }
    }
}

impl Backend for LinuxBackend {
    fn now(&self) -> u64 {
        self.clock.get()
    }

    fn refresh(&mut self) {
        // Events up to now are covered by this read.
        if let Some(ev) = &self.events {
            ev.clear();
        }
        // The walk has its own deadline; this one bounds the whole read.
        let hard = self.atspi.deadline + Duration::from_secs(1);
        let snap = self
            .rt
            .block_on(async { tokio::time::timeout(hard, self.atspi.snapshot(self.app.as_deref())).await })
            .unwrap_or_else(|_| Err(anyhow::anyhow!("snapshot timed out")));
        let mut ui = match snap {
            Ok((mut ui, app)) => {
                ui.app = app.clone();
                if app.is_some() {
                    self.app_name = app;
                }
                ui
            }
            Err(_) => Ui {
                unavailable: true,
                ..Ui::default()
            },
        };
        let clients = if hypr::detected() {
            hypr::clients_within(Duration::from_millis(500)).unwrap_or_default()
        } else {
            Vec::new()
        };
        let front = self.atspi.front.address.as_deref();
        let shown = front.and_then(|a| clients.iter().find(|w| w.address == a));
        // The keyboard goes to the active window, also when the view shows another app.
        let active = hypr::active_within(Duration::from_millis(500)).ok().flatten();
        ui.terminal_in_front = active.iter().chain(shown).any(term_context::is_terminal);
        if self.app.is_none()
            && let Some(note) = shown.and_then(|w| active_terminal_note(w, &clients))
        {
            ui.context = Some(match ui.context.take() {
                Some(c) => format!("{note} {c}"),
                None => note,
            });
        }
        ui.terminal = terminal::capture(60);
        ui.terminal_output = ui
            .terminal
            .as_ref()
            .filter(|_| !self.typed.is_empty())
            .map(|t| terminal::without_typed(t, &self.typed));
        ui.files = self
            .files
            .iter()
            .filter(|f| expand(f).exists())
            .cloned()
            .collect();
        self.ui = ui;
        self.catch_up();
    }

    fn snapshot(&self) -> &Ui {
        &self.ui
    }

    fn advance(&mut self, until: u64) {
        let real = self.real_ms();
        if until > real {
            let wait = Duration::from_millis(until - real);
            let woke = match &self.events {
                Some(ev) => ev.wait(wait),
                None => {
                    std::thread::sleep(wait);
                    false
                }
            };
            if woke {
                // A window event: return early, at the real time.
                let now = self.real_ms().min(until).max(self.clock.get() + 1);
                self.clock.set(now);
                return;
            }
        }
        // Report exactly the requested wake time; the next refresh catches up to real time.
        if until > self.clock.get() {
            self.clock.set(until);
        } else {
            self.clock.set(self.clock.get() + 1);
        }
    }

    fn dispatch(&mut self, effect: Effect) -> Result<(), DispatchError> {
        let at_ms = self.real_ms();
        let desc = describe(&effect, &self.ui);
        if self.dry_run {
            self.log.push(Logged {
                at_ms,
                effect: desc,
                ok: true,
                note: "dry run".into(),
            });
            return Ok(());
        }
        self.note_effect(&effect, &desc);
        let r = self.run_effect(&effect);
        let (ok, note) = match &r {
            Ok(n) => (true, n.clone()),
            Err((_, n)) => (false, n.clone()),
        };
        self.log.push(Logged {
            at_ms,
            effect: desc,
            ok,
            note,
        });
        // Let the app react before the runtime's next fresh read.
        std::thread::sleep(Duration::from_millis(40));
        // The next step's timeout starts now, not when this one was sent.
        self.catch_up();
        r.map(|_| ()).map_err(|(e, _)| e)
    }
}

/// On Hyprland, when the shown window is a terminal: its tty, foreground
/// command and cwd, read from /proc.
fn active_terminal_note(window: &hypr::Window, clients: &[hypr::Window]) -> Option<String> {
    term_context::context_for(window, clients).map(|c| term_context::summary(&c))
}

/// One log line for an effect; acted-on nodes are named from `ui`, the
/// snapshot the step was resolved against.
pub fn describe(effect: &Effect, ui: &Ui) -> String {
    match effect {
        Effect::Act {
            action: Action::SetValue(v),
            id,
            ..
        } => format!(
            "set_value {} ({} chars)",
            parachute_core::view::label(ui, *id),
            v.chars().count()
        ),
        Effect::Act { action, id, .. } => format!(
            "{} {}",
            format!("{action:?}").to_lowercase(),
            parachute_core::view::label(ui, *id)
        ),
        Effect::Key { chord, .. } => format!("key {chord}"),
        Effect::Type { text, .. } => format!("type ({} chars)", text.chars().count()),
        Effect::Open(t) => format!("open {t}"),
        Effect::Switch(t) => format!("switch {t}"),
        Effect::Call(n) => format!("call {n}"),
        Effect::Shell(c) => format!("shell {}", c.chars().take(80).collect::<String>()),
    }
}

impl parachute_core::agent::Platform for LinuxBackend {
    fn platform(&self) -> &'static str {
        "linux"
    }

    fn other_windows(&mut self) -> String {
        // The window shown, by identity: another one may well have the same title.
        let atspi::Front { address, root } = &self.atspi.front;
        if hypr::detected() {
            // The compositor knows every window, terminals included.
            let clients = hypr::clients();
            // One chosen by app name has no known address.
            let title = self.ui.window.as_ref().filter(|_| address.is_none());
            let terms = term_context::terminal_contexts(&clients);
            return clients
                .iter()
                .filter(|w| Some(&w.address) != address.as_ref() && Some(&w.title) != title)
                .filter(|w| !w.title.is_empty())
                .take(15)
                .map(|w| match terms.get(&w.address) {
                    Some(c) => format!("  {:?} app {:?} {}\n", w.title, w.class, term_context::summary(c)),
                    None => format!("  {:?} app {:?}\n", w.title, w.class),
                })
                .collect();
        }
        // Nice to have: an app that does not answer must not hold up the look at the screen.
        let read = async { tokio::time::timeout(Duration::from_millis(1500), self.atspi.windows()).await };
        match self.rt.block_on(read).unwrap_or_else(|_| Ok(Vec::new())) {
            Ok(ws) => ws
                .into_iter()
                .filter(|(app, title, _, obj)| {
                    Some(obj) != root.as_ref() && app != "gnome-shell" && !title.is_empty()
                })
                .take(15)
                .map(|(app, title, ..)| format!("  {title:?} app {app:?}\n"))
                .collect(),
            Err(_) => String::new(),
        }
    }

    fn watch_files(&mut self, files: Vec<String>) {
        LinuxBackend::watch_files(self, files)
    }

    fn changed_since(&mut self, path: &str, since: std::time::SystemTime) -> bool {
        changed_since(&expand(path), since)
    }

    fn set_cancel(&mut self, cancel: Option<Arc<AtomicBool>>) {
        self.cancel = cancel;
    }

    fn can_open(&mut self, name: &str) -> bool {
        // Only where `open` can wait for the window (Hyprland), and only an app with no
        // window yet: whether to reuse an open window is the planner's call.
        if self.dry_run || !hypr::detected() {
            return false;
        }
        let Some(id) = launch::find_exact(name) else {
            return false;
        };
        // Without the list nobody knows whether the app is open already.
        let Ok(clients) = hypr::clients_within(Duration::from_millis(1000)) else {
            return false;
        };
        let (id, name) = (id.to_lowercase(), name.to_lowercase());
        !clients.iter().any(|w| {
            let (class, title) = (w.class.to_lowercase(), w.title.to_lowercase());
            class == id
                || class.contains(&name)
                || id.contains(&class) && !class.is_empty()
                || title.contains(&name)
        })
    }

    fn drain_log(&mut self) -> Vec<String> {
        self.log
            .drain(..)
            .map(|l| {
                format!(
                    "{} {}{}",
                    l.effect,
                    if l.ok { "ok" } else { "FAILED" },
                    if l.note.is_empty() {
                        String::new()
                    } else {
                        format!(" ({})", l.note)
                    }
                )
            })
            .collect()
    }
}

/// Focus an open window whose class or title matches `target` (case ignored). Hyprland only for now.
fn switch_to(target: &str) -> anyhow::Result<String> {
    if !hypr::detected() {
        anyhow::bail!("switching windows is only supported on Hyprland so far; use open");
    }
    let clients = hypr::clients_within(Duration::from_millis(1500))?;
    let found =
        best_window(&clients, target).ok_or_else(|| anyhow::anyhow!("no open window matches {target:?}"))?;
    hypr::dispatch(&hypr_lua::Dispatch::Focus(found.selector()))?;
    Ok(format!("{} \"{}\"", found.class, found.title))
}

#[cfg(test)]
mod file_tests {
    use super::changed_since;
    use std::time::{Duration, SystemTime};

    #[test]
    fn a_file_is_new_by_its_change_time() {
        // The test binary itself: written before this test started, whatever its own dates say.
        let file = std::env::current_exe().expect("the test binary");
        let now = SystemTime::now();
        assert!(!changed_since(&file, now + Duration::from_secs(1)));
        assert!(changed_since(&file, SystemTime::UNIX_EPOCH));
        assert!(!changed_since(
            &file.with_extension("missing"),
            SystemTime::UNIX_EPOCH
        ));
    }
}

/// The window `target` names: an exact class, then an exact title, then a part of a class, then
/// a part of a title. Of several alike, the one used last (the one in front, if it is among them).
fn best_window<'a>(windows: &'a [hypr::Window], target: &str) -> Option<&'a hypr::Window> {
    let t = target.trim().to_lowercase();
    if t.is_empty() {
        return None;
    }
    let rank = |w: &hypr::Window| {
        let (class, title) = (w.class.to_lowercase(), w.title.to_lowercase());
        [
            class == t,
            title.trim() == t,
            class.contains(&t),
            title.contains(&t),
        ]
        .iter()
        .position(|hit| *hit)
    };
    let last_used = |w: &hypr::Window| w.focus_history_id.filter(|n| *n >= 0).unwrap_or(i32::MAX);
    windows
        .iter()
        .filter_map(|w| Some(((rank(w)?, last_used(w)), w)))
        .min_by_key(|(key, _)| *key)
        .map(|(_, w)| w)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// hunt-linux-fable #15, hunt-linux-astra #21.
    #[test]
    fn switch_prefers_exact_names_and_the_window_used_last() {
        let windows = hypr::parse_clients(
            r#"[{"address":"0xa","class":"chromium","title":"Old tab - Chromium","focusHistoryID":5},
                {"address":"0xb","class":"chromium","title":"Draft - Chromium","focusHistoryID":0},
                {"address":"0xc","class":"browser","title":"Work Calendar","focusHistoryID":1},
                {"address":"0xd","class":"organizer","title":"Calendar","focusHistoryID":9}]"#,
        );
        let pick = |t: &str| best_window(&windows, t).map(|w| w.address.as_str());
        assert_eq!(pick("chromium"), Some("0xb"));
        assert_eq!(pick("Calendar"), Some("0xd"));
        assert_eq!(pick("work"), Some("0xc"));
        assert_eq!(pick("old tab"), Some("0xa"));
        assert_eq!(pick("missing"), None);
        assert_eq!(pick(" "), None);
    }
}
