// SPDX-License-Identifier: Apache-2.0 AND MIT
// Parachute's AT-SPI client. matching_window, kept_beside_window,
// is_window_role and their tests, and the placeholder-text rule, are adapted
// from agent-sh/computer-use-linux 7767c18 (src/atspi_tree.rs,
// src/tree_encoding.rs), Copyright (c) 2026 Avi Fenesh, MIT.
// See NOTICE at the repository root.

//! A small AT-SPI client over zbus. Reads the active window as a pruned
//! `parachute_core::Ui` and performs semantic actions on its nodes.
//!
//! Calls for one tree level are sent together, so a walk costs a few round
//! trips per level instead of five per node.
use anyhow::{Context, Result, anyhow};
use futures_util::future::join_all;
use parachute_core::{Node, Ui};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Mutex;
use std::time::Duration;
use tokio::time::{Instant, timeout, timeout_at};
use zbus::zvariant::OwnedObjectPath;
use zbus::{Connection, Proxy};

const ACC: &str = "org.a11y.atspi.Accessible";
const EDITABLE: &str = "org.a11y.atspi.EditableText";
const REGISTRY: &str = "org.a11y.atspi.Registry";
const ROOT: &str = "/org/a11y/atspi/accessible/root";
const NULL_PATH: &str = "/org/a11y/atspi/null";

/// An accessible object's address on the AT-SPI bus.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ObjRef {
    pub bus: String,
    pub path: String,
}

/// AT-SPI state names by bit index (atspi-constants.h, AtspiStateType).
const STATES: &[&str] = &[
    "invalid",
    "active",
    "armed",
    "busy",
    "checked",
    "collapsed",
    "defunct",
    "editable",
    "enabled",
    "expandable",
    "expanded",
    "focusable",
    "focused",
    "has_tooltip",
    "horizontal",
    "iconified",
    "modal",
    "multi_line",
    "multiselectable",
    "opaque",
    "pressed",
    "resizable",
    "selectable",
    "selected",
    "sensitive",
    "showing",
    "single_line",
    "stale",
    "transient",
    "vertical",
    "visible",
    "manages_descendants",
    "indeterminate",
    "required",
    "truncated",
    "animated",
    "invalid_entry",
    "supports_autocompletion",
    "selectable_text",
    "is_default",
    "visited",
    "checkable",
    "has_popup",
    "read_only",
];

/// Roles we keep even without a name: things you can act on.
const INTERACTIVE: &[&str] = &[
    "button",
    "toggle",
    "checkbox",
    "radio",
    "menuitem",
    "menu",
    "input",
    "combobox",
    "tab",
    "item",
    "link",
    "slider",
    "spinbutton",
    "switch",
    "cell",
    "scrollbar",
    "dialog",
    "alert",
];

/// Containers we never show, only descend through.
const SKIP: &[&str] = &[
    "filler",
    "panel",
    "unknown",
    "redundant_object",
    "section",
    "scroll_pane",
    "viewport",
    "layered_pane",
    "split_pane",
    "internal_frame",
    "grouping",
    "invalid",
];

fn short_role(role: &str, states: &BTreeSet<String>) -> String {
    let r = match role {
        "push button" | "button" => "button",
        "toggle button" => "toggle",
        "check box" => "checkbox",
        "radio button" => "radio",
        "menu item" | "check menu item" | "radio menu item" | "tearoff menu item" => "menuitem",
        "entry" | "password text" | "search box" => "input",
        "text" | "text box" | "paragraph" | "document text" | "editbar" if states.contains("editable") => {
            "input"
        }
        "text box" => "text",
        "page tab" => "tab",
        "page tab list" => "tablist",
        "list item" | "tree item" => "item",
        "table cell" => "cell",
        "label" | "static" | "caption" => "text",
        "combo box" => "combobox",
        "spin button" => "spinbutton",
        "tool bar" => "toolbar",
        "menu bar" => "menubar",
        "status bar" => "statusbar",
        "file chooser" => "dialog",
        "frame" | "window" => "window",
        "alert" | "notification" => "alert",
        "document web" | "document frame" => "document",
        other => return other.replace(' ', "_"),
    };
    r.to_string()
}

struct Raw {
    obj: ObjRef,
    name: String,
    role: String,
    states: BTreeSet<String>,
    children: Vec<ObjRef>,
    interfaces: Vec<String>,
    value: String,
    /// x, y, width, height relative to the window, if the node has a Component.
    extents: Option<Rect>,
    /// Part of it gave no answer.
    partial: bool,
}

/// A rectangle in window coordinates: x, y, width, height.
type Rect = (i32, i32, i32, i32);

/// A node waiting to be read in the walk: object, depth among shown
/// ancestors, is the window root, nearest shown ancestor, enclosing viewport.
type Pending = (ObjRef, u16, bool, Option<usize>, Option<Rect>);

/// AT-SPI coordinate type for `GetExtents`: relative to the toplevel window.
const COORD_WINDOW: u32 = 1;

/// True if `r` lies wholly outside `view`. Empty rectangles (zero width or
/// height, as toolkits report for nodes they have not laid out) never count
/// as offscreen, because their position says nothing. Nothing is inside an
/// empty `view` (two panes that do not overlap).
fn outside(r: Rect, view: Rect) -> bool {
    if r.2 <= 0 || r.3 <= 0 {
        return false;
    }
    let (_, _, w, h) = intersect(r, view);
    w <= 0 || h <= 0
}

/// The common part of two rectangles; without one, its width or height is 0.
fn intersect(a: Rect, b: Rect) -> Rect {
    // Toolkits report i32::MIN or MAX for "nowhere", so edges are added in 64 bits.
    let span = |a: i32, al: i32, b: i32, bl: i32| {
        let start = a.max(b);
        let end = (i64::from(a) + i64::from(al)).min(i64::from(b) + i64::from(bl));
        let len = (end - i64::from(start)).clamp(0, i64::from(i32::MAX));
        (start, i32::try_from(len).unwrap_or(i32::MAX))
    };
    let (x, w) = span(a.0, a.2, b.0, b.2);
    let (y, h) = span(a.1, a.3, b.1, b.3);
    (x, y, w, h)
}

/// Why an action did not happen, or may not have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failed {
    /// The app said no, or was never asked: nothing happened.
    Refused(String),
    /// Asked, but no answer came: it may have happened.
    Unanswered(String),
}

/// How long an app may take to answer an action. Some answer only when the dialog they opened
/// is closed again.
const ACTION_TIMEOUT: Duration = Duration::from_secs(3);
/// How long one app may take to say its name or state, where others are asked too.
const APP_TIMEOUT: Duration = Duration::from_millis(250);

fn error_name(e: &zbus::Error) -> Option<&str> {
    match e {
        zbus::Error::MethodError(name, _, _) => Some(name.as_str()),
        _ => None,
    }
}

/// The answer to a call got lost, as opposed to an answer that says no.
fn answer_lost(e: &zbus::Error) -> bool {
    error_name(e).is_none_or(|n| {
        ["NoReply", "Timeout", "TimedOut", "Disconnected"]
            .iter()
            .any(|lost| n == format!("org.freedesktop.DBus.Error.{lost}"))
    })
}

/// The object is gone, as opposed to there but unreadable.
fn object_gone(e: &zbus::Error) -> bool {
    error_name(e).is_some_and(|n| {
        [
            "UnknownObject",
            "UnknownMethod",
            "UnknownInterface",
            "ServiceUnknown",
            "NameHasNoOwner",
        ]
        .iter()
        .any(|gone| n == format!("org.freedesktop.DBus.Error.{gone}"))
    })
}

/// Which of a node's actions a click means. An app may list "show menu" first, so only known
/// names count, and then the first that is not known to be something else.
fn click_action(names: &[&str]) -> Option<usize> {
    const CLICKS: [&str; 9] = [
        "click",
        "press",
        "doDefault",
        "do default",
        "activate",
        "toggle",
        "open",
        "jump",
        "select",
    ];
    const OTHERS: [&str; 10] = [
        "menu",
        "scroll",
        "expand",
        "collapse",
        "edit",
        "focus",
        "increment",
        "decrement",
        "increase",
        "decrease",
    ];
    CLICKS
        .iter()
        .find_map(|want| names.iter().position(|n| n.eq_ignore_ascii_case(want)))
        .or_else(|| {
            names.iter().position(|n| {
                let n = n.to_lowercase();
                !OTHERS.iter().any(|other| n.contains(other))
            })
        })
}

/// The part of a window that identifies it: its address in the compositor, where there is one,
/// and its accessible object.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Front {
    pub address: Option<String>,
    pub root: Option<ObjRef>,
}

pub struct Atspi {
    conn: Connection,
    ids: HashMap<ObjRef, u64>,
    refs: HashMap<u64, ObjRef>,
    next_id: u64,
    pub max_nodes: usize,
    /// The window of the last snapshot.
    pub front: Front,
    /// The window and the objects of the last snapshot, to retire the ids of those that went.
    walked: Option<(ObjRef, HashSet<ObjRef>)>,
    /// How long one snapshot may take; the walk stops there and keeps what it read.
    pub deadline: Duration,
    /// Bus name -> process id (0 = unknown). Unique bus names are never
    /// reused within a bus's lifetime, so entries never go stale.
    pids: Mutex<HashMap<String, u32>>,
}

/// The window chosen for a snapshot.
pub struct Picked {
    pub app: String,
    pub title: String,
    /// The window itself, first, then what Chromium hangs beside it
    /// (popups, menus, dialogs) under the same app root.
    pub roots: Vec<ObjRef>,
    /// Its address in the compositor, if that is where it was found.
    pub address: Option<String>,
}

/// What a snapshot is of.
enum Choice {
    /// No window is in front, or none belongs to the wanted app.
    Nothing,
    /// The compositor knows the window, but its contents cannot be read, for the reason given
    /// (none = it simply has no accessibility tree, e.g. a terminal).
    Bare(Box<crate::hypr::Window>, Option<&'static str>),
    Tree(Picked),
}

/// Why the contents of a window are not shown.
const TWINS: &str = "(tree incomplete: this app has several windows that look alike, so their contents are not shown; keys and typing go to the one in front)";

/// U+FFFC, the character AT-SPI text uses for each embedded child object.
const OBJECT_REPLACEMENT: char = '\u{fffc}';

/// Text with the embedded-object placeholders removed; empty if that is all
/// it was (a container's placeholder, not readable copy).
fn readable_text(text: &str) -> String {
    if text.chars().all(|c| c == OBJECT_REPLACEMENT || c.is_whitespace()) {
        return String::new();
    }
    if text.contains(OBJECT_REPLACEMENT) {
        text.replace(OBJECT_REPLACEMENT, "")
    } else {
        text.to_string()
    }
}

/// The text of an input field: spaces the user typed are text, so a field with only blanks is
/// not an empty one. (An empty rich-text field reads as one line break.)
fn typed_text(text: &str) -> String {
    if text.contains(OBJECT_REPLACEMENT) || text.chars().all(|c| c == '\n' || c == '\r') {
        return readable_text(text);
    }
    text.to_string()
}

/// Which app-root children (`(role, name)`) stay when `chosen` is the
/// targeted window: it, and every child that is not a window of its own:
/// a named frame (GTK 4 calls it `window`), or a dialog whose title is in
/// `others`, the titles of the app's other windows in the compositor.
fn kept_beside_window(children: &[(String, Option<String>)], chosen: usize, others: &[String]) -> Vec<bool> {
    children
        .iter()
        .enumerate()
        .map(|(index, (role, name))| {
            let name = name.as_deref().unwrap_or("").trim();
            let own_window = matches!(role.as_str(), "frame" | "window")
                || is_window_role(role) && others.iter().any(|o| o.trim() == name);
            index == chosen || name.is_empty() || !own_window
        })
        .collect()
}

/// Nodes that clip and scroll their content: web documents and scroll panes.
fn is_viewport(role: &str) -> bool {
    matches!(
        role,
        "document web" | "document frame" | "scroll pane" | "viewport"
    )
}

fn is_window_role(role: &str) -> bool {
    matches!(role, "frame" | "window" | "dialog" | "file chooser")
}

/// Index of the one window among an app root's children (`(role, name)`)
/// that `title` names, when the root has at least two windows. An exact name
/// wins, then a case-insensitive one. Then come names that only resemble the
/// title ([`resembles`]): the one the app says is `active`, if it is among
/// them, else the longest that the title decorates, else the only one that
/// contains it. A tie at the first rule that matches returns `None`.
fn matching_window(
    children: &[(String, Option<String>)],
    active: Option<usize>,
    title: &str,
) -> Option<usize> {
    let windows: Vec<(usize, &str)> = children
        .iter()
        .enumerate()
        .filter(|(_, (role, _))| is_window_role(role))
        .map(|(index, (_, name))| (index, name.as_deref().unwrap_or_default().trim()))
        .collect();
    if windows.len() < 2 {
        return None;
    }
    let title = title.trim();
    let only = |of: Vec<usize>| (of.len() == 1).then(|| of[0]);
    let named = |rule: &dyn Fn(&str) -> bool| -> Vec<usize> {
        windows.iter().filter(|(_, n)| rule(n)).map(|(i, _)| *i).collect()
    };
    for exact in [
        named(&|n| n == title),
        named(&|n| n.to_lowercase() == title.to_lowercase()),
    ] {
        if !exact.is_empty() {
            return only(exact);
        }
    }
    if let Some(a) = active
        && windows.iter().any(|(i, n)| *i == a && resembles(n, title))
    {
        return Some(a);
    }
    let longest = windows
        .iter()
        .filter(|(_, n)| decorates(title, n))
        .map(|(_, n)| n.len())
        .max();
    if let Some(longest) = longest {
        return only(named(&|n| n.len() == longest && decorates(title, n)));
    }
    only(named(&|n| resembles(n, title)))
}

/// `title` is `name` with a decoration (` (...)`, ` - ...` or ` — ...`): the
/// compositor title "PlanetScale - Chromium (Profile 1)" decorates the
/// AT-SPI frame name "PlanetScale - Chromium".
fn decorates(title: &str, name: &str) -> bool {
    let name = name.trim().to_lowercase();
    !name.is_empty()
        && title
            .trim()
            .to_lowercase()
            .strip_prefix(&name)
            .is_some_and(|rest| {
                rest.starts_with(" (") || rest.starts_with(" - ") || rest.starts_with(" \u{2014} ")
            })
}

/// A frame called `name` can be the window the compositor calls `title`.
fn resembles(name: &str, title: &str) -> bool {
    let (n, t) = (name.trim().to_lowercase(), title.trim().to_lowercase());
    !t.is_empty() && n.contains(&t) || decorates(title, name)
}

/// The process that speaks for a Flatpak app on the bus; its id is not the window's.
fn is_flatpak_proxy(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/comm")).is_ok_and(|c| c.trim() == "xdg-dbus-proxy")
}

/// How many objects one snapshot visits, shown or not.
const MAX_OBJECTS: usize = 6000;

/// How much of one field's or paragraph's text is read.
const MAX_TEXT: usize = 2000;

/// Tells the desktop that an assistive tool is running (`org.a11y.Status.IsEnabled`), as a
/// screen reader does. Qt apps, Chromium and Electron apps started from now on then build
/// their accessibility tree; with the switch off (the default on Omarchy) their windows read
/// as empty. It lasts for the login session. Best effort: older buses have no such switch.
async fn announce(session: &Connection) {
    let _ = session
        .call_method(
            Some("org.a11y.Bus"),
            "/org/a11y/bus",
            Some("org.freedesktop.DBus.Properties"),
            "Set",
            &("org.a11y.Status", "IsEnabled", zbus::zvariant::Value::from(true)),
        )
        .await;
}

async fn a11y_connection() -> Result<Connection> {
    // The accessibility bus is separate from the session bus; ask the session bus for it.
    let session = Connection::session()
        .await
        .context("no D-Bus session bus (run inside your desktop session, or set DBUS_SESSION_BUS_ADDRESS)")?;
    let addr: String = session
        .call_method(
            Some("org.a11y.Bus"),
            "/org/a11y/bus",
            Some("org.a11y.Bus"),
            "GetAddress",
            &(),
        )
        .await
        .context("org.a11y.Bus not found: is at-spi2-core installed and running?")?
        .body()
        .deserialize()?;
    announce(&session).await;
    let conn = zbus::connection::Builder::address(addr.as_str())?.build().await?;
    Ok(conn)
}

/// How long the accessibility bus may take to let us in.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);

impl Atspi {
    pub async fn connect() -> Result<Self> {
        let conn = tokio::time::timeout(CONNECT_TIMEOUT, a11y_connection())
            .await
            .map_err(|_| anyhow!("no answer from the accessibility service: is at-spi2-core running?"))??;
        Ok(Self {
            conn,
            ids: HashMap::new(),
            refs: HashMap::new(),
            next_id: 1,
            max_nodes: MAX_OBJECTS,
            front: Front::default(),
            walked: None,
            deadline: Duration::from_secs(2),
            pids: Mutex::new(HashMap::new()),
        })
    }

    pub fn connection(&self) -> &Connection {
        &self.conn
    }

    async fn proxy(&self, obj: &ObjRef, iface: &'static str) -> zbus::Result<Proxy<'static>> {
        zbus::proxy::Builder::new(&self.conn)
            .destination(obj.bus.clone())?
            .path(obj.path.clone())?
            .interface(iface)?
            .cache_properties(zbus::proxy::CacheProperties::No)
            .build()
            .await
    }

    async fn children(&self, obj: &ObjRef) -> zbus::Result<Vec<ObjRef>> {
        let p = self.proxy(obj, ACC).await?;
        let kids: Vec<(String, OwnedObjectPath)> = p.call("GetChildren", &()).await?;
        Ok(kids
            .into_iter()
            .filter(|(_, path)| path.as_str() != NULL_PATH)
            .map(|(bus, path)| ObjRef {
                bus,
                path: path.to_string(),
            })
            .collect())
    }

    async fn states(&self, obj: &ObjRef) -> zbus::Result<BTreeSet<String>> {
        let p = self.proxy(obj, ACC).await?;
        let words: Vec<u32> = p.call("GetState", &()).await?;
        let bits = words.iter().enumerate().flat_map(|(word, bits)| {
            (0..32)
                .filter(move |b| bits & (1 << b) != 0)
                .map(move |b| word * 32 + b)
        });
        Ok(bits
            .filter_map(|b| STATES.get(b))
            .map(|s| (*s).to_string())
            .collect())
    }

    /// Reads one object. `Ok(None)` if it is gone; an error if it is there but gave no answer.
    async fn raw(&self, obj: ObjRef, want_children: bool) -> zbus::Result<Option<Raw>> {
        let p = self.proxy(&obj, ACC).await?;
        let (name, role, state, ifaces, extents) = tokio::join!(
            p.get_property::<String>("Name"),
            p.call::<_, _, String>("GetRoleName", &()),
            self.states(&obj),
            p.call::<_, _, Vec<String>>("GetInterfaces", &()),
            self.extents(&obj),
        );
        let debug = std::env::var_os("PARACHUTE_DEBUG").is_some();
        if debug && (role.is_err() || state.is_err()) {
            eprintln!(
                "raw fail {}: role={:?} state={:?}",
                obj.path,
                role.as_ref().err(),
                state.as_ref().err()
            );
        }
        let (role, mut states) = match (role, state) {
            (Ok(role), Ok(states)) => (role, states),
            (Err(e), _) | (_, Err(e)) if object_gone(&e) => return Ok(None),
            (Err(e), _) | (_, Err(e)) => return Err(e),
        };
        // A node whose name or children gave no answer may hold what a query looks for.
        let mut partial = name.as_ref().is_err_and(|e| !object_gone(e));
        if states.contains("sensitive") {
            states.insert("enabled".into());
        }
        let interfaces = ifaces.unwrap_or_default();
        let children = if want_children {
            match self.children(&obj).await {
                Ok(c) => c,
                Err(e) => {
                    if debug {
                        eprintln!("children fail {} ({role}): {e}", obj.path);
                    }
                    partial |= !object_gone(&e);
                    vec![]
                }
            }
        } else {
            vec![]
        };
        let mut value = String::new();
        let input = short_role(&role, &states) == "input";
        let texty = input
            || matches!(
                role.as_str(),
                "text" | "text box" | "spin button" | "combo box" | "paragraph"
            );
        if texty && role != "password text" && interfaces.iter().any(|i| i == "org.a11y.atspi.Text") {
            let read = async {
                let t = self.proxy(&obj, "org.a11y.atspi.Text").await?;
                // End offset -1 means "to the end". A fixed end past the text is an error in
                // LibreOffice, which left every paragraph of a document empty in the view.
                t.call::<_, _, String>("GetText", &(0i32, -1i32)).await
            };
            match read.await {
                Ok(text) => value = text.chars().take(MAX_TEXT).collect(),
                Err(_) => {
                    states.insert(parachute_core::UNREADABLE.into());
                }
            }
        }
        if value.is_empty()
            && interfaces.iter().any(|i| i == "org.a11y.atspi.Value")
            && role != "scroll bar"
            && let Ok(v) = self.proxy(&obj, "org.a11y.atspi.Value").await
            && let Ok(x) = v.get_property::<f64>("CurrentValue").await
        {
            value = format!("{x}");
            states.remove(parachute_core::UNREADABLE);
        }
        let value = if input {
            typed_text(&value)
        } else {
            readable_text(&value)
        };
        let name = readable_text(&name.unwrap_or_default());
        Ok(Some(Raw {
            obj,
            name,
            role,
            states,
            children,
            interfaces,
            value,
            extents,
            partial,
        }))
    }

    /// The node's rectangle in window coordinates, if it has a Component.
    pub(crate) async fn extents(&self, obj: &ObjRef) -> Option<Rect> {
        let p = self.proxy(obj, "org.a11y.atspi.Component").await.ok()?;
        p.call::<_, _, Rect>("GetExtents", &(COORD_WINDOW,)).await.ok()
    }

    /// The root objects on the accessibility bus.
    async fn roots(&self) -> Result<Vec<ObjRef>> {
        let registry = ObjRef {
            bus: REGISTRY.into(),
            path: ROOT.into(),
        };
        Ok(self.children(&registry).await?)
    }

    /// Top-level apps: (name, root object). An app that does not answer is left out.
    pub async fn apps(&self) -> Result<Vec<(String, ObjRef)>> {
        let apps = self.roots().await?;
        let names = join_all(apps.iter().map(|a| self.name_of(a))).await;
        Ok(apps
            .into_iter()
            .zip(names)
            .filter_map(|(a, n)| Some((n?, a)))
            .filter(|(n, _)| !n.is_empty())
            .collect())
    }

    /// Windows of every app: (app name, window title, states, object). An app that does not
    /// answer in time is left out; it must not hide the others.
    pub async fn windows(&self) -> Result<Vec<(String, String, BTreeSet<String>, ObjRef)>> {
        let apps = self.apps().await?;
        let per_app = join_all(apps.iter().map(|(name, app)| async move {
            let read = async {
                let wins = self.children(app).await.unwrap_or_default();
                join_all(wins.into_iter().map(|w| self.raw(w, false))).await
            };
            let raws = timeout(APP_TIMEOUT * 2, read).await.unwrap_or_default();
            raws.into_iter()
                .filter_map(|r| r.ok().flatten())
                .map(|r| (name.clone(), r.name, r.states, r.obj))
                .collect::<Vec<_>>()
        }))
        .await;
        Ok(per_app.into_iter().flatten().collect())
    }

    /// Whether the process has joined the accessibility bus.
    pub async fn knows_pid(&self, pid: u32) -> bool {
        let Ok(roots) = self.roots().await else {
            return false;
        };
        join_all(roots.iter().map(|r| self.pid_of(&r.bus)))
            .await
            .contains(&Some(pid))
    }

    async fn pid_of(&self, bus: &str) -> Option<u32> {
        if let Some(p) = self.pids.lock().unwrap().get(bus) {
            return (*p != 0).then_some(*p);
        }
        let dbus = zbus::fdo::DBusProxy::new(&self.conn).await.ok()?;
        let name = zbus::names::BusName::try_from(bus.to_string()).ok()?;
        let pid = dbus.get_connection_unix_process_id(name).await.unwrap_or(0);
        self.pids.lock().unwrap().insert(bus.to_string(), pid);
        (pid != 0).then_some(pid)
    }

    /// An app's name, if it answers soon: one hung app must not cost the whole snapshot.
    async fn name_of(&self, obj: &ObjRef) -> Option<String> {
        timeout(APP_TIMEOUT, async {
            let p = self.proxy(obj, ACC).await.ok()?;
            p.get_property::<String>("Name").await.ok()
        })
        .await
        .ok()?
    }

    /// The compositor's active window, found PID first: the app root whose
    /// bus belongs to the window's process (one cached PID lookup per bus),
    /// then the frame whose name matches the title among that app's windows.
    /// A Flatpak app registers through a proxy whose PID is not the window's,
    /// so with no PID match the app name is matched against the window class;
    /// a root of another ordinary process then needs a frame with the title.
    /// A window with no app root at all is never widened to another app.
    async fn pick_hypr(&self, hw: &crate::hypr::Window) -> Result<Choice> {
        let bare = |why| Ok(Choice::Bare(Box::new(hw.clone()), why));
        let roots = self.roots().await?;
        let pids = join_all(roots.iter().map(|r| self.pid_of(&r.bus))).await;
        let mut apps: Vec<ObjRef> = roots
            .iter()
            .zip(&pids)
            .filter(|(_, p)| **p == Some(hw.pid))
            .map(|(r, _)| r.clone())
            .collect();
        let mut by_title_only = false;
        if apps.is_empty() && !hw.class.is_empty() {
            let class = hw.class.to_lowercase();
            let names = join_all(roots.iter().map(|r| self.name_of(r))).await;
            let same_class: Vec<(&ObjRef, Option<u32>)> = roots
                .iter()
                .zip(&pids)
                .zip(names)
                .filter(|(_, n)| {
                    n.as_deref().is_some_and(|n| {
                        let n = n.to_lowercase();
                        !n.is_empty()
                            && (n == class || class.ends_with(&format!(".{n}")) || class.contains(&n))
                    })
                })
                .map(|((r, p), _)| (r, *p))
                .collect();
            by_title_only = !same_class.iter().all(|(_, p)| p.is_none_or(is_flatpak_proxy));
            apps = same_class.into_iter().map(|(r, _)| r.clone()).collect();
        }
        if apps.is_empty() {
            return bare(None);
        }
        // The apps' top-level children, each with the root it belongs to.
        let mut children = Vec::new();
        for (owner, a) in apps.iter().enumerate() {
            children.extend(
                self.children(a)
                    .await
                    .unwrap_or_default()
                    .into_iter()
                    .map(|c| (owner, c)),
            );
        }
        let raws = join_all(children.iter().map(|(_, c)| self.raw(c.clone(), false))).await;
        let mut labels = Vec::new();
        let mut found = Vec::new();
        for ((owner, _), r) in children.iter().zip(raws) {
            if let Ok(Some(r)) = r {
                labels.push((r.role.clone(), Some(r.name.clone())));
                found.push((*owner, r));
            }
        }
        let windows: Vec<usize> = (0..labels.len())
            .filter(|i| is_window_role(&labels[*i].0))
            .collect();
        let only = |of: Vec<usize>| (of.len() == 1).then(|| of[0]);
        let active = only(
            windows
                .iter()
                .copied()
                .filter(|i| found[*i].1.states.contains("active"))
                .collect(),
        );
        let titled = |i: &usize| found[*i].1.name.trim() == hw.title.trim();
        let chosen = match windows.len() {
            0 => return bare(None),
            1 if by_title_only
                && !titled(&windows[0])
                && !resembles(&found[windows[0]].1.name, &hw.title) =>
            {
                return bare(None);
            }
            1 => Some(windows[0]),
            _ => matching_window(&labels, active, &hw.title).or_else(|| {
                // Several with this very title: the app or the size may tell them apart.
                let mut tied: Vec<usize> = windows.iter().copied().filter(titled).collect();
                if tied.is_empty() && !by_title_only {
                    tied = windows.clone();
                }
                active.filter(|a| tied.contains(a)).or_else(|| {
                    let size = hw.size?;
                    let fits = |i: &usize| {
                        found[*i].1.extents.is_some_and(|(_, _, w, h)| {
                            i64::from(w) == i64::from(size[0]) && i64::from(h) == i64::from(size[1])
                        })
                    };
                    only(tied.into_iter().filter(fits).collect())
                })
            }),
        };
        let Some(c) = chosen else {
            // Showing them together would offer buttons of a window that is not in front.
            return bare((!by_title_only).then_some(TWINS));
        };
        let others: Vec<String> = if windows.len() > 1 {
            let all = crate::hypr::clients_within(APP_TIMEOUT).unwrap_or_default();
            let siblings = all
                .into_iter()
                .filter(|w| w.pid == hw.pid && w.address != hw.address);
            siblings.map(|w| w.title).collect()
        } else {
            Vec::new()
        };
        let keep = kept_beside_window(&labels, c, &others);
        let owner = found[c].0;
        let beside = (0..found.len()).filter(|i| *i != c && keep[*i] && found[*i].0 == owner);
        let roots = std::iter::once(c)
            .chain(beside)
            .map(|i| found[i].1.obj.clone())
            .collect();
        Ok(Choice::Tree(Picked {
            app: self
                .name_of(&apps[owner])
                .await
                .unwrap_or_else(|| hw.class.clone()),
            title: hw.title.clone(),
            roots,
            address: Some(hw.address.clone()),
        }))
    }

    /// The window to work in. On Hyprland, the compositor says which window is
    /// active (AT-SPI has no focus there); elsewhere the AT-SPI `active` state does.
    /// With `app`, the newest showing window of that app.
    async fn pick_window(&self, app: Option<&str>) -> Result<Choice> {
        let on_hyprland = crate::hypr::detected();
        // Blocks the walk's clock, so it gets no more than the walk has.
        let active = || crate::hypr::active_within(self.deadline.min(Duration::from_millis(1000)));
        if app.is_none() && on_hyprland {
            return match active()? {
                Some(hw) => self.pick_hypr(&hw).await,
                None => Ok(Choice::Nothing),
            };
        }
        let wins = self.windows().await?;
        let want = |a: &str| {
            app.is_none_or(|x| a.eq_ignore_ascii_case(x) || a.to_lowercase().contains(&x.to_lowercase()))
        };
        let chosen = wins
            .iter()
            .find(|(a, _, s, _)| want(a) && s.contains("active"))
            .or_else(|| {
                app?;
                let mut newest = wins.iter().rev();
                newest
                    .find(|(a, _, s, _)| want(a) && s.contains("showing"))
                    .or_else(|| wins.iter().rev().find(|(a, ..)| want(a)))
            });
        if let Some((a, t, _, o)) = chosen {
            return Ok(Choice::Tree(Picked {
                app: a.clone(),
                title: t.clone(),
                roots: vec![o.clone()],
                address: None,
            }));
        }
        // The wanted app may be one without a tree, but then it must be the one in front.
        Ok(match on_hyprland.then(active).transpose()?.flatten() {
            Some(hw) if want(&hw.class) || want(&hw.title) => Choice::Bare(Box::new(hw), None),
            _ => Choice::Nothing,
        })
    }

    /// Checks that the window of the last snapshot is the one in front now, and returns its
    /// address in the compositor (none off Hyprland, or when no window is in front).
    pub async fn check_front(&self) -> Result<Option<String>> {
        let Front { address, root } = &self.front;
        if !crate::hypr::detected() {
            if let Some(root) = root {
                let states = timeout(APP_TIMEOUT * 2, self.states(root))
                    .await
                    .map_err(|_| anyhow!("the app does not answer"))??;
                anyhow::ensure!(states.contains("active"), "its window is not in front");
            }
            return Ok(None);
        }
        let now =
            crate::hypr::active_within(APP_TIMEOUT * 2).context("cannot tell which window is in front")?;
        let same = match (&now, address, root) {
            (Some(now), Some(address), _) => now.address == *address,
            // Chosen by app name, so its address is not known: is the active window that one?
            (Some(now), None, Some(root)) => timeout(APP_TIMEOUT * 4, self.pick_hypr(now))
                .await
                .is_ok_and(|p| matches!(p, Ok(Choice::Tree(p)) if p.roots.first() == Some(root))),
            (None, None, None) => true,
            _ => false,
        };
        anyhow::ensure!(same, "another window is in front");
        Ok(now.map(|w| w.address))
    }

    fn id_for(&mut self, obj: &ObjRef) -> u64 {
        if let Some(id) = self.ids.get(obj) {
            return *id;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.ids.insert(obj.clone(), id);
        self.refs.insert(id, obj.clone());
        id
    }

    /// After a complete read of `root`: objects it no longer shows lose their ids, so a new
    /// object at the same address cannot pass for the old one.
    fn retire(&mut self, root: &ObjRef, shown: HashSet<ObjRef>, complete: bool) {
        let old = match self.walked.take() {
            Some((r, old)) if r == *root => old,
            _ => HashSet::new(),
        };
        let mut keep = shown;
        for gone in old {
            if keep.contains(&gone) {
                continue;
            }
            if !complete {
                keep.insert(gone);
            } else if let Some(id) = self.ids.remove(&gone) {
                self.refs.remove(&id);
            }
        }
        self.walked = Some((root.clone(), keep));
    }

    pub fn resolve(&self, id: u64) -> Option<&ObjRef> {
        self.refs.get(&id)
    }

    /// Walk a window breadth-first, one batch of calls per level, and prune.
    pub async fn snapshot(&mut self, app: Option<&str>) -> Result<(Ui, Option<String>)> {
        let deadline = Instant::now() + self.deadline;
        self.front = Front::default();
        let choice = timeout_at(deadline, self.pick_window(app))
            .await
            .map_err(|_| anyhow!("no answer from the accessibility bus within {:?}", self.deadline))??;
        let Picked {
            app: app_name,
            title,
            roots,
            address,
        } = match choice {
            Choice::Tree(picked) => picked,
            Choice::Bare(hw, why) => {
                self.front.address = Some(hw.address);
                let ui = Ui {
                    window: Some(hw.title),
                    app: Some(hw.class.clone()),
                    partial: why.is_some(),
                    context: why.map(String::from),
                    ..Ui::default()
                };
                return Ok((ui, Some(hw.class)));
            }
            Choice::Nothing => return Ok((Ui::default(), None)),
        };
        self.front = Front {
            address,
            root: roots.first().cloned(),
        };
        // Fetch breadth-first (one batch of calls per level), then print depth-first.
        // Each entry: (raw, depth among shown ancestors, nearest shown ancestor).
        let mut order: Vec<(Raw, u16, Option<usize>)> = Vec::new();
        // Only the window itself counts as a root; what sits beside it must be showing.
        // The last field is the viewport the node is seen through: the nearest
        // scrolling ancestor (a web document or a scrolled pane), if any.
        let mut level: Vec<Pending> = roots
            .into_iter()
            .enumerate()
            .map(|(i, r)| (r, 0, i == 0, None, None))
            .collect();
        // An app may list an object twice, or as its own descendant; each is read once.
        let mut scheduled: HashSet<ObjRef> = level.iter().map(|(o, ..)| o.clone()).collect();
        let mut budget = MAX_OBJECTS;
        let mut truncated = false;
        let mut unanswered = 0usize;
        let mut too_many = false;
        let this: &Self = self;
        while !level.is_empty() && budget > 0 {
            if Instant::now() >= deadline {
                truncated = true;
                break;
            }
            let take = level.len().min(budget);
            let over = level.len() > take;
            budget -= take;
            // Each read has the snapshot's deadline, so one hung app costs at
            // most that, and the reads that did answer are kept.
            let raws = join_all(level.drain(..take).map(|(o, d, root, parent, view)| async move {
                (
                    timeout_at(deadline, this.raw(o, true)).await,
                    d,
                    root,
                    parent,
                    view,
                )
            }))
            .await;
            let mut next = Vec::new();
            for (raw, depth, is_root, parent, view) in raws {
                let mut raw = match raw {
                    Ok(Ok(Some(r))) => r,
                    Ok(Ok(None)) => continue,
                    Ok(Err(_)) => {
                        unanswered += 1;
                        continue;
                    }
                    Err(_) => {
                        truncated = true;
                        continue;
                    }
                };
                if std::env::var_os("PARACHUTE_DEBUG").is_some() {
                    eprintln!(
                        "d{depth} {} {:?} kids={} {:?}",
                        raw.role,
                        raw.name,
                        raw.children.len(),
                        raw.states
                            .iter()
                            .filter(|s| matches!(s.as_str(), "showing" | "visible" | "editable"))
                            .collect::<Vec<_>>()
                    );
                }
                unanswered += usize::from(raw.partial);
                // Hidden subtrees are skipped whole. The window root itself always counts.
                if !is_root && !raw.states.contains("showing") && !raw.states.contains("visible") {
                    continue;
                }
                if let (Some(r), Some(v)) = (raw.extents, view)
                    && outside(r, v)
                {
                    raw.states.insert("offscreen".into());
                }
                // A document or a scrolled pane clips what is inside it, within what clips itself.
                let view = match (raw.extents, view) {
                    (Some(r), outer) if is_viewport(&raw.role) && r.2 > 0 && r.3 > 0 => {
                        Some(outer.map_or(r, |o| intersect(r, o)))
                    }
                    _ => view,
                };
                let role = short_role(&raw.role, &raw.states);
                let named = !raw.name.trim().is_empty() || !raw.value.is_empty();
                let shown = !is_root
                    && !SKIP.contains(&role.as_str())
                    && (INTERACTIVE.contains(&role.as_str()) || named);
                let (child_depth, child_parent) = if shown {
                    (depth + 1, Some(order.len()))
                } else {
                    (depth, parent)
                };
                let kids = raw.children.clone();
                if shown {
                    order.push((raw, depth, parent));
                }
                for c in kids.into_iter().filter(|c| scheduled.insert(c.clone())) {
                    next.push((c, child_depth, false, child_parent, view));
                }
            }
            level = next;
            too_many |= over;
        }
        too_many |= !truncated && !level.is_empty();
        let mut kids: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
        for (i, (_, _, parent)) in order.iter().enumerate() {
            kids.entry(*parent).or_default().push(i);
        }
        let mut dfs = Vec::with_capacity(order.len());
        let mut stack: Vec<usize> = kids.get(&None).cloned().unwrap_or_default();
        stack.reverse();
        while let Some(i) = stack.pop() {
            dfs.push(i);
            if let Some(ch) = kids.get(&Some(i)) {
                stack.extend(ch.iter().rev());
            }
        }
        let mut slots: Vec<Option<(Raw, u16, Option<usize>)>> = order.into_iter().map(Some).collect();
        let order: Vec<(Raw, u16)> = dfs
            .into_iter()
            .filter_map(|i| slots[i].take())
            .map(|(r, d, _)| (r, d))
            .collect();
        too_many |= order.len() > self.max_nodes;
        let partial = truncated || too_many || unanswered > 0;
        if let Some(root) = self.front.root.clone() {
            let shown = order.iter().map(|(r, _)| r.obj.clone()).collect();
            self.retire(&root, shown, !partial);
        }
        let context = if truncated {
            Some(format!(
                "(tree incomplete: stopped after {} ms)",
                self.deadline.as_millis()
            ))
        } else if too_many {
            Some("(tree incomplete: too many elements)".to_string())
        } else {
            (unanswered > 0).then(|| format!("(tree incomplete: {unanswered} parts gave no answer)"))
        };
        let mut nodes = Vec::new();
        let mut focus = None;
        for (raw, depth) in order.into_iter().take(self.max_nodes) {
            let role = short_role(&raw.role, &raw.states);
            let id = self.id_for(&raw.obj);
            if raw.states.contains("focused") {
                focus = Some(id);
            }
            let mut states = raw.states.clone();
            // Never send a password's contents anywhere.
            let value = if raw.role == "password text" {
                String::new()
            } else {
                raw.value.clone()
            };
            if raw.interfaces.iter().any(|i| i == "org.a11y.atspi.Action") {
                states.insert("actionable".into());
            }
            nodes.push(Node {
                id,
                role,
                name: raw.name.trim().to_string(),
                value,
                states,
                depth,
            });
        }
        Ok((
            Ui {
                window: Some(title),
                app: None,
                focus,
                nodes,
                partial,
                context,
                ..Ui::default()
            },
            Some(app_name),
        ))
    }

    /// One action call, answered within [`ACTION_TIMEOUT`].
    async fn act<B, R>(
        &self,
        obj: &ObjRef,
        iface: &'static str,
        method: &'static str,
        body: &B,
    ) -> Result<R, Failed>
    where
        B: serde::Serialize + zbus::zvariant::DynamicType,
        R: for<'d> zbus::zvariant::DynamicDeserialize<'d>,
    {
        let p = self
            .proxy(obj, iface)
            .await
            .map_err(|e| Failed::Refused(e.to_string()))?;
        match timeout(ACTION_TIMEOUT, p.call(method, body)).await {
            Ok(Ok(answer)) => Ok(answer),
            Ok(Err(e)) if answer_lost(&e) => Err(Failed::Unanswered(format!("{method}: {e}"))),
            Ok(Err(e)) => Err(Failed::Refused(format!("{method}: {e}"))),
            Err(_) => Err(Failed::Unanswered(format!(
                "{method}: the app did not answer within {} s; it may still act on it",
                ACTION_TIMEOUT.as_secs()
            ))),
        }
    }

    /// An action whose answer says whether it was done.
    async fn done<B>(
        &self,
        obj: &ObjRef,
        iface: &'static str,
        method: &'static str,
        body: &B,
    ) -> Result<(), Failed>
    where
        B: serde::Serialize + zbus::zvariant::DynamicType,
    {
        if self.act::<_, bool>(obj, iface, method, body).await? {
            return Ok(());
        }
        Err(Failed::Refused(format!("{method}: the app refused")))
    }

    pub async fn do_click(&self, obj: &ObjRef) -> Result<(), Failed> {
        const ACTION: &str = "org.a11y.atspi.Action";
        // Asking for the list does nothing, so a failure here is never "it may have happened".
        let actions: Vec<(String, String, String)> = self
            .act(obj, ACTION, "GetActions", &())
            .await
            .map_err(|e| Failed::Refused(format!("no actions to click with: {e:?}")))?;
        let names: Vec<&str> = actions.iter().map(|(n, ..)| n.as_str()).collect();
        let pick = click_action(&names)
            .ok_or_else(|| Failed::Refused(format!("none of its actions is a click: {names:?}")))?;
        self.done(obj, ACTION, "DoAction", &(pick as i32)).await
    }

    /// A click on a text field puts the caret there. Its own action would not do: in GTK 3 the
    /// only one is "activate", which is Enter, and in GTK 4 it reports success and does nothing.
    pub async fn click_input(&self, obj: &ObjRef) -> Result<(), Failed> {
        match self.focus_input(obj).await {
            Err(Failed::Refused(why)) => {
                const ACTION: &str = "org.a11y.atspi.Action";
                let actions: Vec<(String, String, String)> =
                    self.act(obj, ACTION, "GetActions", &()).await.unwrap_or_default();
                let names: Vec<&str> = actions.iter().map(|(n, ..)| n.as_str()).collect();
                if let Some(pick) =
                    click_action(&names).filter(|i| !names[*i].eq_ignore_ascii_case("activate"))
                {
                    self.done(obj, ACTION, "DoAction", &(pick as i32)).await?;
                    if self.wait_focused(obj).await {
                        return Ok(());
                    }
                }
                Err(Failed::Refused(why))
            }
            r => r,
        }
    }

    pub async fn grab_focus(&self, obj: &ObjRef) -> Result<(), Failed> {
        self.done(obj, "org.a11y.atspi.Component", "GrabFocus", &()).await
    }

    /// Focus a text field, and see that it has the focus: what is typed next goes there.
    pub async fn focus_input(&self, obj: &ObjRef) -> Result<(), Failed> {
        const HINT: &str = "the field did not take the focus; use set_value, or reach it with Tab";
        if self.has_focus(obj).await {
            return Ok(());
        }
        self.grab_focus(obj).await.map_err(|e| match e {
            Failed::Refused(why) => Failed::Refused(format!("{HINT} ({why})")),
            e => e,
        })?;
        if self.wait_focused(obj).await {
            return Ok(());
        }
        Err(Failed::Refused(HINT.into()))
    }

    async fn wait_focused(&self, obj: &ObjRef) -> bool {
        let end = Instant::now() + Duration::from_millis(500);
        loop {
            if self.has_focus(obj).await {
                return true;
            }
            if Instant::now() >= end {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    }

    /// The object has the keyboard focus, itself, through a part of it (the entry in a search
    /// box), or as a part of the rich-text field that has it.
    pub async fn has_focus(&self, obj: &ObjRef) -> bool {
        let look = async {
            let states = self.states(obj).await.ok()?;
            if states.contains("focused") {
                return Some(true);
            }
            let mut level = vec![obj.clone()];
            for _ in 0..2 {
                let kids = join_all(level.iter().map(|o| self.children(o))).await;
                level = kids
                    .into_iter()
                    .filter_map(Result::ok)
                    .flatten()
                    .take(12)
                    .collect();
                let states = join_all(level.iter().map(|o| self.states(o))).await;
                if states.iter().flatten().any(|s| s.contains("focused")) {
                    return Some(true);
                }
            }
            let mut at = obj.clone();
            for _ in 0..6 {
                let p = self.proxy(&at, ACC).await.ok()?;
                let (bus, path) = p.get_property::<(String, OwnedObjectPath)>("Parent").await.ok()?;
                at = ObjRef {
                    bus,
                    path: path.to_string(),
                };
                let states = self.states(&at).await.ok()?;
                if !states.contains("editable") {
                    return Some(false);
                }
                if states.contains("focused") {
                    return Some(true);
                }
            }
            Some(false)
        };
        timeout(APP_TIMEOUT * 2, look)
            .await
            .ok()
            .flatten()
            .unwrap_or(false)
    }

    /// How long the app counts `text` in `InsertText`: the interface says bytes, Qt takes UTF-16
    /// units. Too long a count makes Qt add rubbish, too short a one cuts the text.
    async fn insert_length(&self, obj: &ObjRef, text: &str) -> i32 {
        let root = ObjRef {
            bus: obj.bus.clone(),
            path: ROOT.into(),
        };
        let toolkit = timeout(APP_TIMEOUT, async {
            let p = self.proxy(&root, "org.a11y.atspi.Application").await.ok()?;
            p.get_property::<String>("ToolkitName").await.ok()
        })
        .await
        .ok()
        .flatten()
        .unwrap_or_default();
        let length = if toolkit.eq_ignore_ascii_case("qt") {
            text.encode_utf16().count()
        } else {
            text.len()
        };
        i32::try_from(length).unwrap_or(i32::MAX)
    }

    async fn text_property(&self, obj: &ObjRef, name: &'static str) -> Result<i32, Failed> {
        let read = timeout(APP_TIMEOUT * 2, async {
            self.proxy(obj, "org.a11y.atspi.Text")
                .await?
                .get_property::<i32>(name)
                .await
        });
        match read.await {
            Ok(Ok(n)) if n >= 0 => Ok(n),
            _ => Err(Failed::Refused(format!("the field does not tell its {name}"))),
        }
    }

    /// Insert at the caret, without a keyboard.
    pub async fn insert_text(&self, obj: &ObjRef, text: &str) -> Result<(), Failed> {
        let caret = self.text_property(obj, "CaretOffset").await?;
        let length = self.insert_length(obj, text).await;
        self.done(obj, EDITABLE, "InsertText", &(caret, text, length))
            .await
    }

    /// Replace the whole text, without a keyboard. (Inserting over a selection does not replace it.)
    pub async fn replace_text(&self, obj: &ObjRef, text: &str) -> Result<(), Failed> {
        let count = self.text_property(obj, "CharacterCount").await?;
        let length = self.insert_length(obj, text).await;
        if count > 0 {
            self.done(obj, EDITABLE, "DeleteText", &(0i32, count)).await?;
        }
        if text.is_empty() {
            return Ok(());
        }
        // The old text is gone by now, so a refusal here is not "nothing happened".
        let inserted = self
            .done(obj, EDITABLE, "InsertText", &(0i32, text, length))
            .await;
        inserted.map_err(|e| match e {
            Failed::Refused(why) if count > 0 => Failed::Unanswered(why),
            e => e,
        })
    }

    pub async fn set_text(&self, obj: &ObjRef, text: &str) -> Result<(), Failed> {
        self.done(obj, EDITABLE, "SetTextContents", &(text,)).await
    }

    /// `SetTextContents`, then read the text back for up to 1 s. Errors if
    /// the call failed or the toolkit answered false.
    pub async fn set_text_verified(
        &self,
        obj: &ObjRef,
        text: &str,
    ) -> Result<crate::atspi_verify::Outcome, Failed> {
        use crate::atspi_verify::{Outcome, verify};
        self.set_text(obj, text).await?;
        // From here on the text is set; what fails now is only the check.
        let role = timeout(APP_TIMEOUT * 2, async {
            self.proxy(obj, ACC)
                .await?
                .call::<_, _, String>("GetRoleName", &())
                .await
        });
        let password = matches!(role.await, Ok(Ok(r)) if r == "password text");
        let Ok(t) = self.proxy(obj, "org.a11y.atspi.Text").await else {
            return Ok(Outcome::ReadbackFailed);
        };
        Ok(verify(&t, password, text).await)
    }

    /// Key events through AT-SPI's device controller. Works on X11 and on
    /// compositors that implement it; the caller verifies the effect anyway.
    /// `code` is an evdev key code, as for uinput.
    pub async fn key(&self, code: u16, down: bool) -> Result<()> {
        let controller = ObjRef {
            bus: REGISTRY.into(),
            path: "/org/a11y/atspi/registry/deviceeventcontroller".into(),
        };
        let p = self
            .proxy(&controller, "org.a11y.atspi.DeviceEventController")
            .await?;
        // Kinds 0 (press) and 1 (release) take a hardware code, which X counts from 8.
        let (code, kind) = (i32::from(code) + 8, if down { 0u32 } else { 1u32 });
        let event = (code, "", kind);
        let sent = p.call::<_, _, ()>("GenerateKeyboardEvent", &event);
        timeout(ACTION_TIMEOUT, sent)
            .await
            .map_err(|_| anyhow!("no answer to a key event"))??;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn offscreen_means_wholly_outside_the_viewport() {
        let view = (0, 100, 800, 600);
        assert!(!outside((10, 120, 100, 20), view), "inside");
        assert!(
            !outside((10, 690, 100, 20), view),
            "partly inside the bottom edge"
        );
        assert!(outside((10, 900, 100, 20), view), "below");
        assert!(outside((10, 50, 100, 20), view), "above");
        assert!(!outside((10, 900, 0, 0), view), "empty rectangles say nothing");
    }

    use super::*;

    fn app_children(children: &[(&str, &str)]) -> Vec<(String, Option<String>)> {
        children
            .iter()
            .map(|(role, name)| (role.to_string(), Some(name.to_string())))
            .collect()
    }

    #[test]
    fn a_window_title_picks_one_of_several_app_windows() {
        let chromium = app_children(&[
            ("frame", "GitHub - Chromium"),
            ("frame", "PlanetScale - Chromium"),
            ("menu", ""),
        ]);
        assert_eq!(
            matching_window(&chromium, None, "PlanetScale - Chromium"),
            Some(1)
        );
        assert_eq!(
            matching_window(&chromium, None, "planetscale - chromium"),
            Some(1)
        );
        assert_eq!(matching_window(&chromium, None, "PlanetScale"), Some(1));
        assert_eq!(matching_window(&chromium, None, "Chromium"), None);
        assert_eq!(matching_window(&chromium, None, "Gmail"), None);
    }

    #[test]
    fn a_decorated_compositor_title_picks_the_frame_it_decorates() {
        let chromium = app_children(&[
            ("frame", "GitHub - Chromium"),
            ("frame", "PlanetScale - Chromium"),
        ]);
        assert_eq!(
            matching_window(&chromium, None, "PlanetScale - Chromium (Profile 1)"),
            Some(1)
        );
        let nested = app_children(&[("frame", "Docs"), ("frame", "Docs - Settings")]);
        assert_eq!(
            matching_window(&nested, None, "Docs - Settings (Profile 1)"),
            Some(1)
        );
        let generic = app_children(&[("frame", "Settings"), ("frame", "Mail")]);
        assert_eq!(
            matching_window(&generic, None, "Docs - Settings (Profile 1)"),
            None
        );
        assert_eq!(matching_window(&generic, None, "Mailbox"), None);
    }

    #[test]
    fn an_exact_window_name_wins_over_a_substring_match() {
        let windows = app_children(&[("frame", "Docs"), ("frame", "Docs - Settings")]);
        assert_eq!(matching_window(&windows, None, "Docs"), Some(0));
    }

    #[test]
    fn narrowing_keeps_popups_and_dialogs_beside_the_window() {
        let chromium = app_children(&[
            ("frame", "GitHub - Chromium"),
            ("frame", "PlanetScale - Chromium"),
            ("window", ""),
            ("dialog", "Open File"),
            ("menu", ""),
        ]);
        let chosen = matching_window(&chromium, None, "PlanetScale").unwrap();
        assert_eq!(
            kept_beside_window(&chromium, chosen, &[]),
            [false, true, true, true, true]
        );
        // A dialog the compositor lists as another window is one.
        assert!(!kept_beside_window(&chromium, chosen, &["Open File".into()])[3]);
        // hunt-linux-astra #17: GTK 4 calls its frames "window".
        let gtk4 = app_children(&[("window", "Main"), ("window", "Private letter"), ("window", "")]);
        assert_eq!(kept_beside_window(&gtk4, 0, &[]), [true, false, true]);
    }

    #[test]
    fn one_window_is_never_narrowed() {
        let single = app_children(&[("frame", "PlanetScale - Chromium"), ("menu", "")]);
        assert_eq!(matching_window(&single, None, "PlanetScale"), None);
    }

    /// cross-linux-astra new #1.
    #[test]
    fn the_active_frame_wins_over_one_that_only_contains_the_title() {
        let app = app_children(&[("frame", "Notes"), ("frame", "Old Notes - Editor")]);
        assert_eq!(matching_window(&app, Some(0), "Notes - Editor"), Some(0));
        // An exact title is stronger than the active state, which toolkits get wrong.
        assert_eq!(matching_window(&app, Some(0), "Old Notes - Editor"), Some(1));
        assert_eq!(matching_window(&app, Some(1), "Notes"), Some(0));
        assert!(!resembles("Notes", "Project - Chromium"));
    }

    /// hunt-linux-astra #27, #28.
    #[test]
    fn rectangles_never_overflow_and_clips_add_up() {
        assert!(outside((i32::MAX, 80, 50, 50), (0, 0, 100, 100)));
        assert!(outside((i32::MIN, i32::MIN, 50, 50), (0, 0, 100, 100)));
        let clip = intersect((0, 50, 100, 400), (0, 0, 100, 100));
        assert_eq!(clip, (0, 50, 100, 50));
        assert!(outside((0, 250, 50, 50), clip));
        let nothing = intersect((0, 0, 10, 10), (50, 50, 10, 10));
        assert!(outside((0, 0, 5, 5), nothing));
    }

    /// cross-linux-astra new #5, cross-linux-opus B.
    #[test]
    fn a_click_is_not_whatever_action_comes_first() {
        assert_eq!(click_action(&["show menu", "doDefault"]), Some(1));
        assert_eq!(click_action(&["expand or contract", "edit", "activate"]), Some(2));
        assert_eq!(click_action(&["ShowMenu", "SetFocus"]), None);
        assert_eq!(click_action(&["", "showContextMenu"]), Some(0));
        assert_eq!(click_action(&[]), None);
    }

    /// hunt-linux-astra #23.
    #[test]
    fn typed_blanks_are_not_an_empty_field() {
        assert_eq!(typed_text("   "), "   ");
        assert_eq!(typed_text("\n"), "");
        assert_eq!(typed_text("\u{fffc}"), "");
    }

    #[test]
    fn placeholder_text_is_dropped() {
        assert_eq!(readable_text("\u{fffc}\u{fffc} \n\u{fffc}"), "");
        assert_eq!(readable_text("Price \u{fffc}$5"), "Price $5");
        assert_eq!(readable_text("plain"), "plain");
        assert_eq!(readable_text(""), "");
    }
}
