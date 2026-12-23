//! Android backend for Parachute.
//!
//! The phone side is our app (android/ in this repo): an accessibility service with
//! one method dispatcher, `AndroidHost`. This crate is the core side. It speaks the
//! dispatcher's methods through a [`Transport`]:
//! - host mode: [`adb::Adb`], the core runs on a computer and reaches the phone over ADB;
//! - on-device: JNI (`jni_shell`, Android builds only), the core runs inside the app.
//!
//! Both carry the same methods and JSON, so everything above the transport is shared.
pub mod adb;
#[cfg(target_os = "android")]
mod jni_shell;
pub mod ondevice;
pub mod runs;
pub mod tree;

use parachute_core::{Action, Backend, DispatchError, Effect, Ui};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

/// Why a method call gave no result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallError {
    /// The phone answered: it did not do it. Nothing happened.
    Refused(String),
    /// No answer arrived. For an action this is not proof that nothing happened.
    Lost(String),
}

impl CallError {
    pub fn text(&self) -> &str {
        match self {
            Self::Refused(s) | Self::Lost(s) => s,
        }
    }
}

/// Carries one method call to `AndroidHost` on the phone and returns its `result`.
pub trait Transport {
    fn call(&mut self, method: &str, args: Value) -> Result<Value, CallError>;
}

impl<T: Transport + ?Sized> Transport for Box<T> {
    fn call(&mut self, method: &str, args: Value) -> Result<Value, CallError> {
        (**self).call(method, args)
    }
}

/// How long an `open` that ended on the old app's screen waits for the new app to come to the front.
const OPEN_WAIT: Duration = Duration::from_millis(if cfg!(test) { 0 } else { 2500 });

/// One line per effect, for the action log.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Logged {
    pub at_ms: u64,
    pub effect: String,
    pub ok: bool,
    pub note: String,
}

pub struct AndroidPlatform<T: Transport> {
    transport: T,
    start: Instant,
    clock: std::cell::Cell<u64>,
    screen: tree::Screen,
    ids: tree::Ids,
    /// The field text was last put into: Enter goes to it, even when `set_value` left the
    /// input focus elsewhere (web pages do).
    last_filled: Option<u64>,
    /// (package, label) of every app with a launcher icon.
    apps: Vec<(String, String)>,
    /// Why the last read failed, if it did.
    pub read_error: Option<String>,
    pub log: Vec<Logged>,
    pub dry_run: bool,
}

/// Appended to the system prompt on Android; the shared prompt's defaults are Linux's.
pub const NOTES: &str = r#"# This device is an Android phone
- W (window) is the app's package name, shown after `app` on the VIEW's first line. The VIEW is the whole screen of that app; the status bar is left out.
- {"open": "<app label or package>"} starts an app from INSTALLED APPS below. It also takes a link: {"open":"https://example.com"}, {"open":"tel:5551234"} (opens the dialer with the number filled in, without calling), {"open":"smsto:5551234"} (opens a message draft to that number, without sending).
- Keys are phone keys, with no modifiers: {"key":{"window":W,"chord":"Back"}}, "Home" (the home screen), "Recents", "Notifications", "Enter" (the keyboard's action key on the focused field: Search, Go, Next or Send), "Backspace", "PageDown" and "PageUp" (scroll the main list to see more).
- There is no shell, no terminal and no files: never use shell steps or file/output predicates.
- Fill fields with set_value on the input node. `type` appends to the focused field.
- A row with a switch shows as text "<title>" next to switch "<title>"; click the switch. Its state is [checked] when on, so use {"exists":{"role":"switch","name":"<title>","state":"checked"}} as the goal.
- A list marked [scrollable] may hold more rows than shown; use PageDown, then look again.
- After Back or Home the app changes; end the segment there.
- Opening the dialer or a message draft prepares it only. Never press Call or Send unless the TASK asks for the call or the message to really go out.
"#;

fn is_uri(target: &str) -> bool {
    match target.split_once(':') {
        Some((scheme, rest)) => {
            !rest.is_empty()
                && !rest.starts_with(char::is_whitespace)
                && scheme.len() >= 2
                && scheme.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
                && scheme
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        }
        None => false,
    }
}

impl<T: Transport> AndroidPlatform<T> {
    pub fn new(transport: T) -> Self {
        let mut p = Self {
            transport,
            start: Instant::now(),
            clock: std::cell::Cell::new(0),
            screen: tree::Screen::default(),
            ids: tree::Ids::default(),
            last_filled: None,
            apps: Vec::new(),
            read_error: None,
            log: Vec::new(),
            dry_run: false,
        };
        if let Ok(v) = p.transport.call("apps", json!({})) {
            p.apps = v["apps"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|x| {
                            Some((
                                x["package"].as_str()?.to_string(),
                                x["label"].as_str()?.to_string(),
                            ))
                        })
                        .collect()
                })
                .unwrap_or_default();
            p.apps.sort_by_key(|a| a.1.to_lowercase());
        }
        p.refresh();
        p
    }

    pub fn apps(&self) -> &[(String, String)] {
        &self.apps
    }

    fn real_ms(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }

    /// The package for an app named by label or package. Exact matches win; a label
    /// that only contains the words is accepted when exactly one app fits.
    fn find_app(&self, target: &str) -> Result<String, String> {
        let t = target.trim().to_lowercase();
        if let Some((p, _)) = self.apps.iter().find(|(p, _)| p.to_lowercase() == t) {
            return Ok(p.clone());
        }
        let exact: Vec<_> = self.apps.iter().filter(|(_, l)| l.to_lowercase() == t).collect();
        let found = if exact.is_empty() {
            self.apps
                .iter()
                .filter(|(_, l)| l.to_lowercase().contains(&t))
                .collect()
        } else {
            exact
        };
        match found.as_slice() {
            [(p, _)] => Ok(p.clone()),
            [] => Err(format!("no installed app is called {target:?}")),
            many => Err(format!(
                "{target:?} fits several apps: {}",
                many.iter()
                    .map(|(p, l)| format!("{l} ({p})"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
        }
    }

    /// Calls a method that answers `{"done": bool}`.
    fn act(&mut self, method: &str, args: Value) -> Result<Value, (DispatchError, String)> {
        match self.transport.call(method, args) {
            Ok(v) if v["done"].as_bool() == Some(false) => {
                Err((DispatchError::Denied, format!("the phone could not do {method}")))
            }
            Ok(v) => Ok(v),
            Err(CallError::Refused(e)) if e.starts_with("stale") => Err((DispatchError::Stale, e)),
            Err(CallError::Refused(e)) => Err((DispatchError::Denied, e)),
            Err(CallError::Lost(e)) => Err((DispatchError::Indeterminate, e)),
        }
    }

    fn handle_args(&self, id: u64) -> Result<(Value, tree::Handle), (DispatchError, String)> {
        let h = self
            .screen
            .handles
            .get(&id)
            .ok_or((DispatchError::Stale, "node gone".to_string()))?;
        Ok((json!({"gen": self.screen.generation, "id": h.index}), h.clone()))
    }

    /// The field that typing goes to: the one with input focus, else the only field on screen.
    fn typing_target(&self) -> Result<u64, (DispatchError, String)> {
        let ui = &self.screen.ui;
        let editable = |id: &u64| self.screen.handles.get(id).is_some_and(|h| h.editable);
        if let Some(id) = ui.focus.filter(editable) {
            return Ok(id);
        }
        let fields: Vec<u64> = ui.nodes.iter().map(|n| n.id).filter(editable).collect();
        match fields.as_slice() {
            [one] => Ok(*one),
            _ => Err((DispatchError::Denied, "no text field has focus".into())),
        }
    }

    /// Changes the end of a field on the phone, from the field's own text: the read holds at most 400
    /// characters of it, without the spaces round them. `Ok(true)` when the phone saw the text change.
    fn edit(&mut self, method: &str, id: u64, text: Option<&str>) -> Result<bool, (DispatchError, String)> {
        let (mut args, _) = self.handle_args(id)?;
        if let Some(text) = text {
            args["text"] = json!(text);
        }
        self.last_filled = Some(id);
        self.act(method, args)
            .map(|v| v["changed"].as_bool() == Some(true))
    }

    fn set_text(&mut self, id: u64, text: &str) -> Result<String, (DispatchError, String)> {
        let (mut args, _) = self.handle_args(id)?;
        args["text"] = json!(text);
        self.last_filled = Some(id);
        self.act("set_text", args).map(|_| "ACTION_SET_TEXT".to_string())
    }

    fn key(&mut self, chord: &str) -> Result<String, (DispatchError, String)> {
        let k = chord.trim().to_ascii_lowercase().replace([' ', '_'], "");
        let global = |a: &str| json!({"action": a});
        match k.as_str() {
            "back" | "escape" | "esc" => self.act("global", global("back")).map(|_| "global back".into()),
            "home" => self.act("global", global("home")).map(|_| "global home".into()),
            "recents" | "overview" | "appswitch" => self
                .act("global", global("recents"))
                .map(|_| "global recents".into()),
            "notifications" => self
                .act("global", global("notifications"))
                .map(|_| "global notifications".into()),
            "quicksettings" => self
                .act("global", global("quick_settings"))
                .map(|_| "global quick settings".into()),
            "enter" | "return" => {
                // Setting a field's text does not always give it the input focus; without it
                // the keyboard's action key goes nowhere, or to another field.
                let filled = self
                    .last_filled
                    .take()
                    .filter(|id| self.screen.ui.focus != Some(*id));
                if let Some((args, _)) = filled.and_then(|id| self.handle_args(id).ok()) {
                    let _ = self.act("focus", args);
                }
                self.act("global", global("enter"))
                    .map(|_| "keyboard action on the focused field".into())
            }
            "backspace" => {
                let id = self.typing_target()?;
                self.edit("delete_last", id, None)
                    .map(|_| "removed the last character".into())
            }
            "pagedown" | "down" | "pageup" | "up" | "left" | "right" => {
                let direction = k.trim_start_matches("page");
                // The largest scrollable area is the page's main list.
                let target = self
                    .screen
                    .handles
                    .values()
                    .filter(|h| h.scrollable)
                    .max_by_key(|h| h.area)
                    .map(|h| h.index);
                let mut args = json!({"direction": direction});
                if let Some(index) = target {
                    args["gen"] = json!(self.screen.generation);
                    args["id"] = json!(index);
                }
                self.act("scroll", args).map(|_| format!("scroll {direction}"))
            }
            _ => Err((
                DispatchError::Denied,
                format!(
                    "no key {chord:?} on a phone; use Back, Home, Recents, Notifications, Enter, Backspace, PageDown or PageUp"
                ),
            )),
        }
    }

    fn run_effect(&mut self, effect: &Effect) -> Result<String, (DispatchError, String)> {
        let stale = |m: &str| (DispatchError::Stale, m.to_string());
        let app_before = self.screen.ui.app.clone();
        let mut settle = "action";
        let enter = matches!(effect, Effect::Key { chord, .. } if matches!(chord.trim().to_ascii_lowercase().as_str(), "enter" | "return"));
        // Typing that the field itself was not seen to take; the settle wait then has the last word.
        let mut typed_unseen = false;
        // A step that picks another place: Enter is no longer meant for the field filled before it.
        if matches!(effect, Effect::Open(_) | Effect::Switch(_))
            || matches!(effect, Effect::Act { action, .. } if !matches!(action, Action::SetValue(_)))
        {
            self.last_filled = None;
        }
        let long_click = matches!(
            effect,
            Effect::Act {
                action: Action::LongClick,
                ..
            }
        );
        let done = match effect {
            Effect::Act { window, id, action } => {
                if !self.screen.ui.in_window(window) {
                    return Err(stale("app changed"));
                }
                let (args, _) = self.handle_args(*id)?;
                match action {
                    Action::Click => self.act("click", args).map(|v| match v["how"].as_str() {
                        Some("tap") => "tap (no click action)".to_string(),
                        _ => "ACTION_CLICK".to_string(),
                    }),
                    Action::LongClick => {
                        let mut args = args;
                        args["long"] = json!(true);
                        self.act("click", args).map(|v| match v["how"].as_str() {
                            Some("tap") => "long press (no long-click action)".to_string(),
                            _ => "ACTION_LONG_CLICK".to_string(),
                        })
                    }
                    Action::Focus => self.act("focus", args).map(|_| "ACTION_FOCUS".to_string()),
                    Action::SetValue(text) => self.set_text(*id, text),
                }
            }
            Effect::Key { window, chord } => {
                if !self.screen.ui.in_window(window) {
                    return Err(stale("app changed"));
                }
                self.key(chord)
            }
            Effect::Type { window, text } => {
                if !self.screen.ui.in_window(window) {
                    return Err(stale("app changed"));
                }
                let id = self.typing_target()?;
                self.edit("append_text", id, Some(text)).map(|changed| {
                    typed_unseen = !changed;
                    "appended with ACTION_SET_TEXT".to_string()
                })
            }
            Effect::Open(target) if is_uri(target) => {
                settle = "link";
                self.act("open_uri", json!({"uri": target}))
                    .map(|_| "opened the link".to_string())
            }
            Effect::Open(target) => {
                settle = "app";
                let package = self.find_app(target).map_err(|e| (DispatchError::Denied, e))?;
                self.act("launch", json!({"package": package, "fresh": true}))
                    .map(|_| format!("launched {package}"))
            }
            Effect::Switch(target) => {
                settle = "app";
                let package = self.find_app(target).map_err(|e| (DispatchError::Denied, e))?;
                self.act("launch", json!({"package": package, "fresh": false}))
                    .map(|_| format!("switched to {package}"))
            }
            Effect::Call(name) => Err((DispatchError::Denied, format!("unknown skill {name}"))),
            Effect::Shell(_) => Err((DispatchError::Denied, "there is no shell on Android".into())),
        }?;
        // Wait until the screen stops changing (the app's IdleWaiter), instead of a fixed sleep.
        let mut how = match self.transport.call("settle", json!({"kind": settle})) {
            Ok(v) => v["how"].as_str().unwrap_or("").to_string(),
            Err(_) => String::new(),
        };
        if enter && how.starts_with("no_change") {
            // "ok" here would be a lie the planner builds on: a search that was never sent.
            return Err((
                DispatchError::Denied,
                "Enter changed nothing on screen: this field has no keyboard action. Click the form's own button (Search, Go, Send, OK) instead".into(),
            ));
        }
        if typed_unseen && how.starts_with("no_change") {
            // The field refused the text (full, or not the one meant): do not go on as if typed.
            return Err((
                DispatchError::Denied,
                "typing changed nothing on screen: the focused field did not take the text. Use set_value on the field you mean".into(),
            ));
        }
        if long_click && how.starts_with("no_change") {
            // Lists built on the selection library ignore a long press that a service injects.
            return Err((
                DispatchError::Denied,
                "the long press changed nothing on screen: this list ignores it. Select the item another way: a menu command (More options, then Select all, then click the items you do not want), or open the item and use its own menu".into(),
            ));
        }
        // An intent can take a moment to bring its app up. Until then the screen is still the
        // old app's, and the settle wait may end on it ("no change", or "quiet" after the
        // launcher's own animation). `open` promises the planner the app in front, so when the
        // app in front must change (another app was asked for, or a link was opened from the
        // home screen) and has not, wait for it.
        let must_change = match effect {
            Effect::Open(t) if is_uri(t) => {
                how == "no_change" || app_before.as_deref().is_some_and(|a| a.contains("launcher"))
            }
            Effect::Open(t) | Effect::Switch(t) => self.find_app(t).ok() != app_before,
            _ => false,
        };
        if must_change {
            let start = Instant::now();
            loop {
                self.refresh();
                if self.screen.ui.app != app_before {
                    if start.elapsed() > Duration::from_millis(50) {
                        how = format!("app in front after {} ms", start.elapsed().as_millis());
                        if let Ok(v) = self.transport.call("settle", json!({"kind": settle})) {
                            how = format!("{how}, {}", v["how"].as_str().unwrap_or(""));
                        }
                    }
                    break;
                }
                if start.elapsed() >= OPEN_WAIT {
                    break;
                }
                std::thread::sleep(Duration::from_millis(80));
            }
        }
        Ok(if how.is_empty() {
            done
        } else {
            format!("{done}; settled: {how}")
        })
    }
}

impl<T: Transport> Backend for AndroidPlatform<T> {
    fn now(&self) -> u64 {
        self.clock.get()
    }

    fn refresh(&mut self) {
        match self.transport.call("observe", json!({})) {
            Ok(raw) => {
                self.screen = tree::build(&raw, &self.apps, &mut self.ids);
                self.read_error = None;
            }
            Err(e) => {
                self.screen = tree::Screen {
                    ui: Ui {
                        unavailable: true,
                        ..Ui::default()
                    },
                    ..tree::Screen::default()
                };
                self.read_error = Some(e.text().to_string());
            }
        }
        let real = self.real_ms();
        if real > self.clock.get() {
            self.clock.set(real);
        }
    }

    fn snapshot(&self) -> &Ui {
        &self.screen.ui
    }

    fn advance(&mut self, until: u64) {
        let real = self.real_ms();
        if until > real {
            std::thread::sleep(Duration::from_millis(until - real));
        }
        // Report exactly the requested wake time; the next refresh catches up to real time.
        if until > self.clock.get() {
            self.clock.set(until);
        } else {
            self.clock.set(self.clock.get() + 1);
        }
    }

    fn asking(&mut self, effect: &Effect) {
        // The app names the thing in its question; two rows can both say "Delete". Best effort: without
        // an answer the question names the control only.
        let node = match effect {
            Effect::Act { id, .. } => self.handle_args(*id).ok().map(|(args, _)| args),
            _ => None,
        };
        let _ = self.transport.call("aim", node.unwrap_or_else(|| json!({})));
    }

    fn dispatch(&mut self, effect: Effect) -> Result<(), DispatchError> {
        let at_ms = self.real_ms();
        let desc = describe(&effect, &self.screen.ui);
        if self.dry_run {
            self.log.push(Logged {
                at_ms,
                effect: desc,
                ok: true,
                note: "dry run".into(),
            });
            return Ok(());
        }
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
        r.map(|_| ()).map_err(|(e, _)| e)
    }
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

impl<T: Transport> parachute_core::agent::Platform for AndroidPlatform<T> {
    fn platform(&self) -> &'static str {
        "android"
    }

    fn other_windows(&mut self) -> String {
        String::new()
    }

    fn watch_files(&mut self, _files: Vec<String>) {}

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

    fn can_open(&mut self, name: &str) -> bool {
        // Exactly one installed app with this label or package; nothing is guessed.
        let t = name.trim().to_lowercase();
        !self.dry_run
            && !t.is_empty()
            && self
                .apps
                .iter()
                .filter(|(p, l)| p.to_lowercase() == t || l.to_lowercase() == t)
                .count()
                == 1
    }

    fn notes(&mut self) -> String {
        let apps: Vec<String> = self
            .apps
            .iter()
            .take(150)
            .map(|(p, l)| format!("{l} ({p})"))
            .collect();
        format!("{NOTES}\nINSTALLED APPS: {}\n", apps.join(", "))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use parachute_core::{Program, Session};
    use std::cell::RefCell;
    use std::rc::Rc;

    /// A phone with one screen: Settings' Display page with a Dark theme switch and a search field.
    #[derive(Default)]
    pub(crate) struct Phone {
        generation: u64,
        pub(crate) dark: bool,
        query: String,
        /// The field refuses text without saying so; the phone still reports the settle wait as quiet or not.
        settle: Option<&'static str>,
        deaf: bool,
        pub(crate) calls: Vec<String>,
        /// What the user answers when asked about a risky step.
        pub(crate) approve: bool,
        /// What the app answers to a plan (host method `plan`); `None` is an empty answer.
        pub(crate) plan: Option<Value>,
    }

    #[derive(Clone, Default)]
    pub(crate) struct Fake(pub(crate) Rc<RefCell<Phone>>);

    impl Transport for Fake {
        fn call(&mut self, method: &str, args: Value) -> Result<Value, CallError> {
            let mut p = self.0.borrow_mut();
            if method != "observe" {
                p.calls.push(format!("{method} {args}"));
            }
            let fresh = |p: &Phone| args["gen"].as_u64() == Some(p.generation);
            match method {
                "plan" => Ok(p.plan.clone().unwrap_or_else(|| json!({}))),
                "apps" => Ok(json!({"apps": [
                    {"package": "com.android.settings", "label": "Settings"},
                    {"package": "com.google.android.dialer", "label": "Phone"},
                    {"package": "com.google.android.apps.messaging", "label": "Messages"},
                ]})),
                "observe" => {
                    p.generation += 1;
                    let mut switch = vec!["checkable", "clickable"];
                    if p.dark {
                        switch.push("checked");
                    }
                    Ok(
                        json!({"gen": p.generation, "app": "com.android.settings", "nodes": [
                            {"id": 0, "depth": 0, "class": "android.widget.LinearLayout", "bounds": [0, 0, 1000, 200], "flags": ["clickable"]},
                            {"id": 1, "depth": 1, "class": "android.widget.TextView", "text": "Dark theme", "bounds": [0, 0, 500, 200], "flags": []},
                            {"id": 2, "depth": 1, "class": "android.widget.Switch", "bounds": [800, 0, 1000, 200], "flags": switch},
                            {"id": 3, "depth": 0, "class": "android.widget.EditText", "text": p.query.chars().take(400).collect::<String>(), "hint": "Search settings", "bounds": [0, 200, 1000, 300], "flags": ["editable", "focused"]},
                            {"id": 4, "depth": 0, "class": "android.widget.Button", "text": "Call", "bounds": [0, 300, 1000, 400], "flags": ["clickable"]},
                        ]}),
                    )
                }
                "click" if !fresh(&p) => Err(CallError::Refused(
                    "stale: the screen was read again since this handle".into(),
                )),
                "click" => {
                    if args["id"] == 2 {
                        p.dark = !p.dark;
                    }
                    Ok(json!({"done": true, "how": "action"}))
                }
                "set_text" => {
                    p.query = args["text"].as_str().unwrap().to_string();
                    Ok(json!({"done": true}))
                }
                "append_text" | "delete_last" if !p.deaf => {
                    match args["text"].as_str() {
                        Some(t) => p.query.push_str(t),
                        None => drop(p.query.pop()),
                    }
                    Ok(json!({"done": true, "changed": true}))
                }
                "global" if args["action"] == "enter" => {
                    Err(CallError::Refused("no field has input focus".into()))
                }
                "settle" => Ok(json!({"how": p.settle.unwrap_or("quiet")})),
                "approve" => Ok(json!({"approved": p.approve})),
                _ => Ok(json!({"done": true})),
            }
        }
    }

    fn run(phone: &Fake, program: &str) -> Result<(), String> {
        let program = Program::parse(program).map_err(|e| e.to_string())?;
        let mut platform = AndroidPlatform::new(phone.clone());
        Session::new(&program, &mut platform)
            .run()
            .map(|_| ())
            .map_err(|f| serde_json::to_string(&f).unwrap())
    }

    #[test]
    fn clicks_a_switch_by_its_row_title_and_checks_the_state() {
        let phone = Fake::default();
        run(&phone, r#"{"version":1,"steps":[{"act":{"window":"com.android.settings","target":{"role":"switch","name":"Dark theme"},"action":"click"}}],"goal":{"exists":{"role":"switch","name":"Dark theme","state":"checked"}}}"#).unwrap();
        assert!(phone.0.borrow().dark);
        assert!(phone.0.borrow().calls.iter().any(|c| c.starts_with("settle")));
    }

    #[test]
    fn set_value_type_and_backspace_edit_the_field() {
        let phone = Fake::default();
        run(&phone, r#"{"version":1,"steps":[
            {"act":{"window":"Settings","target":{"role":"input","name":"Search settings"},"action":{"set_value":"wif"}}},
            {"type":{"window":"Settings","text":"i!"}},
            {"key":{"window":"Settings","chord":"Backspace"}}
        ],"goal":{"exists":{"role":"input","value":"wifi"}}}"#).unwrap();
        assert_eq!(phone.0.borrow().query, "wifi");
    }

    const FIELD_GOAL: &str = r#""goal":{"window":"com.android.settings"}}"#;

    #[test]
    fn typing_and_backspace_keep_all_of_a_long_text_and_its_spaces() {
        let phone = Fake::default();
        phone.0.borrow_mut().query = "x".repeat(1000);
        run(
            &phone,
            &format!(
                r#"{{"version":1,"steps":[{{"type":{{"window":"Settings","text":" end"}}}}],{FIELD_GOAL}"#
            ),
        )
        .unwrap();
        assert_eq!(phone.0.borrow().query, format!("{} end", "x".repeat(1000)));
        run(
            &phone,
            &format!(r#"{{"version":1,"steps":[{{"key":{{"window":"Settings","chord":"Backspace"}}}}],{FIELD_GOAL}"#),
        )
        .unwrap();
        assert_eq!(phone.0.borrow().query.len(), 1003);
        phone.0.borrow_mut().query = "hello ".into();
        run(
            &phone,
            &format!(
                r#"{{"version":1,"steps":[{{"type":{{"window":"Settings","text":"world"}}}}],{FIELD_GOAL}"#
            ),
        )
        .unwrap();
        assert_eq!(phone.0.borrow().query, "hello world");
    }

    #[test]
    fn typing_is_refused_only_when_the_field_did_not_take_it() {
        let program =
            format!(r#"{{"version":1,"steps":[{{"type":{{"window":"Settings","text":"a"}}}}],{FIELD_GOAL}"#);
        for deaf in [false, true] {
            let phone = Fake::default();
            phone.0.borrow_mut().settle = Some("no_change");
            phone.0.borrow_mut().deaf = deaf;
            assert_eq!(run(&phone, &program).is_err(), deaf);
        }
    }

    #[test]
    fn enter_goes_to_the_field_that_was_focused_last() {
        let act = |id, action| Effect::Act {
            window: "com.android.settings".into(),
            id,
            action,
        };
        let enter = Effect::Key {
            window: "com.android.settings".into(),
            chord: "Enter".into(),
        };
        let phone = Fake::default();
        let mut p = AndroidPlatform::new(phone.clone());
        let id = |p: &AndroidPlatform<Fake>, role: &str| {
            p.snapshot().nodes.iter().find(|n| n.role == role).unwrap().id
        };
        let (field, other) = (id(&p, "input"), id(&p, "button"));
        p.dispatch(act(field, Action::SetValue("first".into()))).unwrap();
        p.dispatch(act(other, Action::Focus)).unwrap();
        p.screen.ui.focus = Some(other);
        let _ = p.dispatch(enter);
        let focused = phone
            .0
            .borrow()
            .calls
            .iter()
            .filter(|c| c.starts_with("focus"))
            .count();
        assert_eq!(focused, 1, "{:?}", phone.0.borrow().calls);
    }

    #[test]
    fn open_takes_labels_packages_and_links() {
        let phone = Fake::default();
        let goal = r#""goal":{"window":"com.android.settings"}}"#;
        run(&phone, &format!(r#"{{"version":1,"steps":[{{"open":"phone"}},{{"open":"com.google.android.apps.messaging"}},{{"open":"tel:5551234"}},{{"key":{{"window":"Settings","chord":"Back"}}}}],{goal}"#)).unwrap();
        let calls = phone.0.borrow().calls.clone();
        assert!(
            calls.contains(&r#"launch {"fresh":true,"package":"com.google.android.dialer"}"#.to_string()),
            "{calls:?}"
        );
        assert!(
            calls.contains(
                &r#"launch {"fresh":true,"package":"com.google.android.apps.messaging"}"#.to_string()
            )
        );
        assert!(calls.contains(&r#"open_uri {"uri":"tel:5551234"}"#.to_string()));
        assert!(calls.contains(&r#"global {"action":"back"}"#.to_string()));
        assert!(
            run(
                &phone,
                &format!(r#"{{"version":1,"steps":[{{"open":"No Such App"}}],{goal}"#)
            )
            .is_err()
        );
    }

    #[test]
    fn refusals_and_unknown_keys_fail_the_step() {
        let phone = Fake::default();
        let goal = r#""goal":{"window":"com.android.settings"}}"#;
        for step in [
            r#"{"key":{"window":"Settings","chord":"Enter"}}"#,
            r#"{"key":{"window":"Settings","chord":"Ctrl+S"}}"#,
            r#"{"shell":"ls"}"#,
            r#"{"call":"anything"}"#,
        ] {
            assert!(
                run(&phone, &format!(r#"{{"version":1,"steps":[{step}],{goal}"#)).is_err(),
                "{step}"
            );
        }
    }

    #[test]
    fn risky_taps_go_through_the_core_policy() {
        use parachute_core::agent::policy::{DenyRisky, Guarded};
        let phone = Fake::default();
        let program = Program::parse(r#"{"version":1,"steps":[{"act":{"window":"Settings","target":{"role":"button","name":"Call"},"action":"click"}}],"goal":{"window":"Settings"}}"#).unwrap();
        let mut platform = AndroidPlatform::new(phone.clone());
        let mut deny = DenyRisky;
        let mut guarded = Guarded {
            inner: &mut platform,
            approver: &mut deny,
            refused: Vec::new(),
            cancel: None,
        };
        assert!(Session::new(&program, &mut guarded).run().is_err());
        assert_eq!(guarded.refused, vec!["click \"Call\"".to_string()]);
        assert!(!phone.0.borrow().calls.iter().any(|c| c.starts_with("click")));
    }

    #[test]
    fn uri_detection() {
        assert!(is_uri("tel:5551234") && is_uri("https://ebay.com") && is_uri("smsto:5551234"));
        assert!(
            !is_uri("Phone") && !is_uri("com.android.chrome") && !is_uri("a:") && !is_uri("Clock: alarms")
        );
    }
}
