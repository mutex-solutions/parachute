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

/// X keysyms for the AT-SPI key fallback.
fn keysym(key: &str) -> Option<u32> {
    let k = key.to_ascii_lowercase();
    Some(match k.as_str() {
        "ctrl" | "control" => 0xffe3,
        "shift" => 0xffe1,
        "alt" => 0xffe9,
        "super" | "meta" | "win" => 0xffeb,
        "enter" | "return" => 0xff0d,
        "esc" | "escape" => 0xff1b,
        "tab" => 0xff09,
        "space" => 0x20,
        "backspace" => 0xff08,
        "delete" | "del" => 0xffff,
        "home" => 0xff50,
        "left" => 0xff51,
        "up" => 0xff52,
        "right" => 0xff53,
        "down" => 0xff54,
        "pageup" => 0xff55,
        "pagedown" => 0xff56,
        "end" => 0xff57,
        f if f.len() >= 2
            && f.starts_with('f')
            && f[1..].parse::<u32>().is_ok_and(|n| (1..=12).contains(&n)) =>
        {
            0xffbe + f[1..].parse::<u32>().unwrap() - 1
        }
        s if s.chars().count() == 1 => s.chars().next().unwrap() as u32,
        _ => return None,
    })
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
                    .and_then(|obj| self.rt.block_on(self.atspi.extents(&obj)))
                    .filter(|(_, _, w, h)| *w > 0 && *h > 0)
                    .and_then(|(x, y, w, h)| {
                        // Bounds are window-relative; Hyprland knows where the window is.
                        let at = hypr::active_window()?.at?;
                        Some([at[0] + x, at[1] + y, w, h])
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

    fn atspi_chord(&self, chord: &str) -> Result<()> {
        let syms: Vec<u32> = chord
            .split('+')
            .map(|p| keysym(p.trim()).ok_or_else(|| anyhow::anyhow!("unknown key {p}")))
            .collect::<Result<_>>()?;
        let (last, mods) = syms.split_last().unwrap();
        self.rt.block_on(async {
            for m in mods {
                self.atspi.generate_key(*m, 0).await?;
            }
            self.atspi.generate_key(*last, 2).await?;
            for m in mods.iter().rev() {
                self.atspi.generate_key(*m, 1).await?;
            }
            anyhow::Ok(())
        })
    }

    fn mutter(&mut self) -> bool {
        if !self.mutter_tried {
            self.mutter_tried = true;
            self.mutter = self.rt.block_on(mutter::MutterKeys::open()).ok();
        }
        self.mutter.is_some()
    }

    fn mutter_keys(&mut self, keys: &[(evdev::KeyCode, bool)]) -> Result<()> {
        let m = self.mutter.as_ref().unwrap();
        self.rt.block_on(async {
            for (k, down) in keys {
                m.key(k.0, *down).await?;
                tokio::time::sleep(Duration::from_millis(3)).await;
            }
            anyhow::Ok(())
        })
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

    fn press(&mut self, chord: &str) -> Result<String> {
        if let Some(k) = self.keyboard() {
            k.chord(chord)?;
            return Ok("uinput".into());
        }
        if self.mutter() {
            let keys = input::parse_chord(chord)?;
            let mut seq: Vec<_> = keys.iter().map(|k| (*k, true)).collect();
            seq.extend(keys.iter().rev().map(|k| (*k, false)));
            self.mutter_keys(&seq)?;
            return Ok("gnome remote desktop".into());
        }
        self.atspi_chord(chord)?;
        Ok("at-spi key event (uinput unavailable)".into())
    }

    fn type_text(&mut self, text: &str) -> Result<String> {
        let cancel = self.cancel.clone();
        let stop = move || cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed));
        if input::can_type(text) {
            if let Some(k) = self.keyboard() {
                k.text(text, &stop)?;
                return Ok("uinput".into());
            }
        } else if vkbd::available() {
            vkbd::type_text(text, &stop)?;
            return Ok("Wayland virtual keyboard".into());
        }
        if input::can_type(text) && self.mutter() {
            let shift = evdev::KeyCode::KEY_LEFTSHIFT;
            let mut seq = Vec::new();
            for c in text.chars() {
                let (k, sh) = input::char_key(c).unwrap();
                if sh {
                    seq.push((shift, true));
                }
                seq.push((k, true));
                seq.push((k, false));
                if sh {
                    seq.push((shift, false));
                }
            }
            self.mutter_keys(&seq)?;
            return Ok("gnome remote desktop".into());
        }
        // Fall back to inserting at the caret of the focused editable node.
        let focus = self.ui.focus.and_then(|id| self.atspi.resolve(id).cloned());
        let Some(obj) = focus else {
            anyhow::bail!("no keyboard that can type this text and no focused text field")
        };
        self.rt.block_on(async {
            let p = zbus::proxy::Builder::<zbus::Proxy>::new(&self.atspi_conn())
                .destination(obj.bus.clone())?
                .path(obj.path.clone())?
                .interface("org.a11y.atspi.Text")?
                .cache_properties(zbus::proxy::CacheProperties::No)
                .build()
                .await?;
            let caret: i32 = p.get_property("CaretOffset").await.unwrap_or(-1);
            let e = zbus::proxy::Builder::<zbus::Proxy>::new(&self.atspi_conn())
                .destination(obj.bus.clone())?
                .path(obj.path.clone())?
                .interface("org.a11y.atspi.EditableText")?
                .cache_properties(zbus::proxy::CacheProperties::No)
                .build()
                .await?;
            let _: bool = e
                .call("InsertText", &(caret.max(0), text, text.chars().count() as i32))
                .await?;
            anyhow::Ok(())
        })?;
        Ok("inserted with EditableText (no keyboard for this text)".into())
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
            joined = joined || self.a11y_apps().difference(apps_before).next().is_some();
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

    fn atspi_conn(&self) -> zbus::Connection {
        self.atspi.connection().clone()
    }

    fn run_effect(&mut self, effect: &Effect) -> Result<String, (DispatchError, String)> {
        let stale = |m: &str| (DispatchError::Stale, m.to_string());
        let fail = |e: anyhow::Error| (DispatchError::Indeterminate, format!("{e:#}"));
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
                if !self.ui.nodes.iter().any(|n| n.id == *id) {
                    return Err(stale("node no longer shown"));
                }
                let r = match action {
                    Action::Click => self
                        .rt
                        .block_on(self.atspi.do_click(&obj))
                        .map(|_| "DoAction".to_string()),
                    // A desktop has no press-and-hold; say what to do instead, so the planner changes course.
                    Action::LongClick => Err(anyhow::anyhow!(
                        "long_click is for touch screens; on a desktop click the item to select it, then use a shortcut (F2 renames, Delete removes, Shift+F10 opens its menu)"
                    )),
                    Action::Focus => self
                        .rt
                        .block_on(self.atspi.grab_focus(&obj))
                        .map(|_| "GrabFocus".to_string()),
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
                            Err(e) => format!("{e:#}"),
                        };
                        // No EditableText, or it did not take: focus, select all, type.
                        let _ = self.rt.block_on(self.atspi.grab_focus(&obj));
                        std::thread::sleep(Duration::from_millis(60));
                        self.press("Ctrl+A")
                            .and_then(|_| {
                                if text.is_empty() {
                                    self.press("Delete")
                                } else {
                                    self.type_text(text)
                                }
                            })
                            .map(|how| format!("{why}; focus + select all + {how}"))
                    }
                };
                // A failed call is not proof nothing happened; the runtime re-reads anyway.
                r.map_err(|e| (DispatchError::Denied, format!("{e:#}")))
            }
            Effect::Key { window, chord } => {
                if !self.ui.in_window(window) {
                    return Err(stale("window changed"));
                }
                self.press(chord).map_err(fail)
            }
            Effect::Type { window, text } => {
                if !self.ui.in_window(window) {
                    return Err(stale("window changed"));
                }
                self.type_text(text).map_err(fail)
            }
            Effect::Open(target) => {
                let before = launch_wait::Before::now();
                let apps_before = self.a11y_apps();
                let id = launch::open(target).map_err(|e| (DispatchError::Denied, format!("{e:#}")))?;
                // The step ends when the app's window is in front, so the next step (or the next
                // look at the screen) meets the app, not the desktop it was started from.
                Ok(
                    match before.wait(self.events.as_ref(), launch_wait::LAUNCH_WAIT) {
                        Some(note) => match self.wait_for_tree(&apps_before) {
                            Some(ms) => format!("launched {id}; {note}, readable {ms} ms later"),
                            None => format!("launched {id}; {note}"),
                        },
                        None => format!("launched {id}"),
                    },
                )
            }
            Effect::Switch(target) => switch_to(target)
                .map(|w| format!("switched to {w}"))
                .map_err(|e| (DispatchError::Denied, format!("{e:#}"))),
            Effect::Call(name) => Err((DispatchError::Denied, format!("unknown skill {name}"))),
            Effect::Shell(cmd) => terminal::run(cmd)
                .map(|_| "sent to the parachute tmux session".to_string())
                .map_err(|e| (DispatchError::Denied, format!("{e:#}"))),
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
        // The keyboard goes to the active window, also when the view shows another app.
        let active = hypr::active_window();
        ui.terminal_in_front = active.as_ref().is_some_and(term_context::is_terminal);
        if self.app.is_none()
            && let Some(note) = active.and_then(|hw| active_terminal_note(&ui, &hw))
        {
            ui.context = Some(match ui.context.take() {
                Some(c) => format!("{note} {c}"),
                None => note,
            });
        }
        ui.terminal = terminal::capture(60);
        ui.files = self
            .files
            .iter()
            .filter(|f| expand(f).exists())
            .cloned()
            .collect();
        self.ui = ui;
        let real = self.real_ms();
        if real > self.clock.get() {
            self.clock.set(real);
        }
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
        r.map(|_| ()).map_err(|(e, _)| e)
    }
}

/// On Hyprland, when the shown window is a terminal: its tty, foreground
/// command and cwd, read from /proc.
fn active_terminal_note(ui: &Ui, hw: &hypr::Window) -> Option<String> {
    if ui.window.as_deref() != Some(hw.title.as_str()) || !term_context::looks_like_terminal_window(hw) {
        return None;
    }
    term_context::context_for(hw, &hypr::clients()).map(|c| term_context::summary(&c))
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
        let current = self.ui.window.clone();
        if hypr::detected() {
            // The compositor knows every window, terminals included.
            let clients = hypr::clients();
            let terms = term_context::terminal_contexts(&clients);
            return clients
                .iter()
                .filter(|w| Some(&w.title) != current.as_ref() && !w.title.is_empty())
                .take(15)
                .map(|w| match terms.get(&w.address) {
                    Some(c) => format!("  {:?} app {:?} {}\n", w.title, w.class, term_context::summary(c)),
                    None => format!("  {:?} app {:?}\n", w.title, w.class),
                })
                .collect();
        }
        match self.windows() {
            Ok(ws) => ws
                .into_iter()
                .filter(|(app, title, _)| {
                    Some(title) != current.as_ref() && app != "gnome-shell" && !title.is_empty()
                })
                .take(15)
                .map(|(app, title, _)| format!("  {title:?} app {app:?}\n"))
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

    fn can_open(&mut self, name: &str) -> bool {
        // Only where `open` can wait for the window (Hyprland), and only an app with no
        // window yet: whether to reuse an open window is the planner's call.
        if self.dry_run || !hypr::detected() {
            return false;
        }
        let Some(id) = launch::find_exact(name) else {
            return false;
        };
        let (id, name) = (id.to_lowercase(), name.to_lowercase());
        !hypr::clients().iter().any(|w| {
            let (class, title) = (w.class.to_lowercase(), w.title.to_lowercase());
            class == id
                || class.contains(&name)
                || id.contains(&class) && !class.is_empty()
                || title.contains(&name)
        })
    }

    fn set_cancel(&mut self, cancel: Option<Arc<AtomicBool>>) {
        self.cancel = cancel;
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

/// Focus an open window whose class or title matches `target` (case ignored).
/// Exact class first, then class or title containing it. Hyprland only for now.
fn switch_to(target: &str) -> anyhow::Result<String> {
    if !hypr::detected() {
        anyhow::bail!("switching windows is only supported on Hyprland so far; use open");
    }
    let t = target.to_lowercase();
    let clients = hypr::clients();
    let found = clients
        .iter()
        .find(|w| w.class.to_lowercase() == t)
        .or_else(|| clients.iter().find(|w| w.class.to_lowercase().contains(&t)))
        .or_else(|| clients.iter().find(|w| w.title.to_lowercase().contains(&t)))
        .ok_or_else(|| anyhow::anyhow!("no open window matches {target:?}"))?;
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
