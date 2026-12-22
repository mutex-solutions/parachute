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
use std::collections::{BTreeSet, HashMap};
use std::sync::Mutex;
use std::time::Duration;
use tokio::time::{Instant, timeout_at};
use zbus::zvariant::{OwnedObjectPath, OwnedValue};
use zbus::{Connection, Proxy};

const ACC: &str = "org.a11y.atspi.Accessible";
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
/// as offscreen, because their position says nothing.
fn outside(r: Rect, view: Rect) -> bool {
    let (x, y, w, h) = r;
    let (vx, vy, vw, vh) = view;
    if w <= 0 || h <= 0 || vw <= 0 || vh <= 0 {
        return false;
    }
    x + w <= vx || y + h <= vy || x >= vx + vw || y >= vy + vh
}

pub struct Atspi {
    conn: Connection,
    ids: HashMap<ObjRef, u64>,
    refs: HashMap<u64, ObjRef>,
    next_id: u64,
    pub max_nodes: usize,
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
}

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

/// Which app-root children (`(role, name)`) stay when `chosen` is the
/// targeted window: it, and every child that is not another named frame.
fn kept_beside_window(children: &[(String, Option<String>)], chosen: usize) -> Vec<bool> {
    children
        .iter()
        .enumerate()
        .map(|(index, (role, name))| {
            index == chosen || role != "frame" || name.as_deref().is_none_or(|name| name.trim().is_empty())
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
/// wins, then a case-insensitive one, then the one name that contains
/// `title`, ignoring case. A tie at the first rule that matches returns
/// `None`. With no match at all, the longest name that `title` starts with,
/// followed by a decoration (` (...)`, ` - ...` or ` — ...`), wins: the
/// compositor title "PlanetScale - Chromium (Profile 1)" decorates the
/// AT-SPI frame name "PlanetScale - Chromium".
fn matching_window(children: &[(String, Option<String>)], title: &str) -> Option<usize> {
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
    let lowered = title.to_lowercase();
    let rules: [&dyn Fn(&str) -> bool; 3] = [
        &|name| name == title,
        &|name| name.to_lowercase() == lowered,
        &|name| name.to_lowercase().contains(&lowered),
    ];
    for rule in rules {
        let mut matches = windows.iter().filter(|(_, name)| rule(name));
        if let Some((index, _)) = matches.next() {
            return matches.next().is_none().then_some(*index);
        }
    }
    let decorated = |name: &str| {
        let name = name.to_lowercase();
        !name.is_empty()
            && lowered.strip_prefix(&name).is_some_and(|rest| {
                rest.starts_with(" (") || rest.starts_with(" - ") || rest.starts_with(" \u{2014} ")
            })
    };
    let decorated_matches = windows.iter().filter(|(_, name)| decorated(name));
    let longest = decorated_matches.clone().map(|(_, name)| name.len()).max()?;
    let mut longest_matches = decorated_matches.filter(|(_, name)| name.len() == longest);
    let (index, _) = longest_matches.next()?;
    longest_matches.next().is_none().then_some(*index)
}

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

impl Atspi {
    pub async fn connect() -> Result<Self> {
        Ok(Self {
            conn: a11y_connection().await?,
            ids: HashMap::new(),
            refs: HashMap::new(),
            next_id: 1,
            max_nodes: 2000,
            deadline: Duration::from_secs(2),
            pids: Mutex::new(HashMap::new()),
        })
    }

    pub fn connection(&self) -> &Connection {
        &self.conn
    }

    async fn proxy(&self, obj: &ObjRef, iface: &'static str) -> Result<Proxy<'static>> {
        Ok(zbus::proxy::Builder::new(&self.conn)
            .destination(obj.bus.clone())?
            .path(obj.path.clone())?
            .interface(iface)?
            .cache_properties(zbus::proxy::CacheProperties::No)
            .build()
            .await?)
    }

    async fn children(&self, obj: &ObjRef) -> Result<Vec<ObjRef>> {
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

    async fn raw(&self, obj: ObjRef, want_children: bool) -> Option<Raw> {
        let p = self.proxy(&obj, ACC).await.ok()?;
        let (name, role, state, ifaces, extents) = tokio::join!(
            p.get_property::<String>("Name"),
            p.call::<_, _, String>("GetRoleName", &()),
            p.call::<_, _, Vec<u32>>("GetState", &()),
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
        let mut states = BTreeSet::new();
        for (word, bits) in state.ok()?.iter().enumerate() {
            for bit in 0..32 {
                if bits & (1 << bit) != 0
                    && let Some(s) = STATES.get(word * 32 + bit)
                {
                    states.insert((*s).to_string());
                }
            }
        }
        if states.contains("sensitive") {
            states.insert("enabled".into());
        }
        let interfaces = ifaces.unwrap_or_default();
        let role = role.ok()?;
        let children = if want_children {
            match self.children(&obj).await {
                Ok(c) => c,
                Err(e) => {
                    if debug {
                        eprintln!("children fail {} ({role}): {e}", obj.path);
                    }
                    vec![]
                }
            }
        } else {
            vec![]
        };
        let mut value = String::new();
        let texty = matches!(
            role.as_str(),
            "entry"
                | "text"
                | "text box"
                | "password text"
                | "spin button"
                | "combo box"
                | "search box"
                | "paragraph"
        );
        if texty
            && role != "password text"
            && interfaces.iter().any(|i| i == "org.a11y.atspi.Text")
            && let Ok(t) = self.proxy(&obj, "org.a11y.atspi.Text").await
            // End offset -1 means "to the end". A fixed end past the text is an error in
            // LibreOffice, which left every paragraph of a document empty in the view.
            && let Ok(s) = t.call::<_, _, String>("GetText", &(0i32, -1i32)).await
        {
            value = s.chars().take(MAX_TEXT).collect();
        }
        if value.is_empty()
            && interfaces.iter().any(|i| i == "org.a11y.atspi.Value")
            && role != "scroll bar"
            && let Ok(v) = self.proxy(&obj, "org.a11y.atspi.Value").await
            && let Ok(x) = v.get_property::<f64>("CurrentValue").await
        {
            value = format!("{x}");
        }
        let value = readable_text(&value);
        let name = readable_text(&name.unwrap_or_default());
        Some(Raw {
            obj,
            name,
            role,
            states,
            children,
            interfaces,
            value,
            extents,
        })
    }

    /// The node's rectangle in window coordinates, if it has a Component.
    pub(crate) async fn extents(&self, obj: &ObjRef) -> Option<Rect> {
        let p = self.proxy(obj, "org.a11y.atspi.Component").await.ok()?;
        p.call::<_, _, Rect>("GetExtents", &(COORD_WINDOW,)).await.ok()
    }

    /// Top-level apps: (name, root object).
    pub async fn apps(&self) -> Result<Vec<(String, ObjRef)>> {
        let root = ObjRef {
            bus: REGISTRY.into(),
            path: ROOT.into(),
        };
        let apps = self.children(&root).await?;
        let names = join_all(apps.iter().map(|a| async move {
            let p = self.proxy(a, ACC).await.ok()?;
            p.get_property::<String>("Name").await.ok()
        }))
        .await;
        Ok(apps
            .into_iter()
            .zip(names)
            .filter_map(|(a, n)| Some((n?, a)))
            .filter(|(n, _)| !n.is_empty())
            .collect())
    }

    /// Windows of every app: (app name, window title, states, object).
    pub async fn windows(&self) -> Result<Vec<(String, String, BTreeSet<String>, ObjRef)>> {
        let apps = self.apps().await?;
        let per_app = join_all(apps.iter().map(|(name, app)| async move {
            let wins = self.children(app).await.unwrap_or_default();
            let raws = join_all(wins.into_iter().map(|w| self.raw(w, false))).await;
            raws.into_iter()
                .flatten()
                .map(|r| (name.clone(), r.name, r.states, r.obj))
                .collect::<Vec<_>>()
        }))
        .await;
        Ok(per_app.into_iter().flatten().collect())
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

    async fn name_of(&self, obj: &ObjRef) -> Option<String> {
        self.proxy(obj, ACC)
            .await
            .ok()?
            .get_property::<String>("Name")
            .await
            .ok()
    }

    /// The compositor's active window, found PID first: the app root whose
    /// bus belongs to the window's process (one cached PID lookup per bus),
    /// then the frame whose name matches the title among that app's windows.
    /// A Flatpak app registers through a proxy whose PID is not the window's,
    /// so with no PID match the app name is matched against the window class.
    /// A window with no app root at all is never widened to another app.
    async fn pick_hypr(&self, hw: &crate::hypr::Window) -> Result<Option<Picked>> {
        let registry = ObjRef {
            bus: REGISTRY.into(),
            path: ROOT.into(),
        };
        let roots = self.children(&registry).await?;
        let pids = join_all(roots.iter().map(|r| self.pid_of(&r.bus))).await;
        let mut apps: Vec<ObjRef> = roots
            .iter()
            .zip(&pids)
            .filter(|(_, p)| **p == Some(hw.pid))
            .map(|(r, _)| r.clone())
            .collect();
        if apps.is_empty() && !hw.class.is_empty() {
            let class = hw.class.to_lowercase();
            let names = join_all(roots.iter().map(|r| self.name_of(r))).await;
            apps = roots
                .iter()
                .zip(names)
                .filter(|(_, n)| {
                    n.as_deref().is_some_and(|n| {
                        let n = n.to_lowercase();
                        !n.is_empty()
                            && (n == class || class.ends_with(&format!(".{n}")) || class.contains(&n))
                    })
                })
                .map(|(r, _)| r.clone())
                .collect();
        }
        let Some(first) = apps.first() else {
            return Ok(None);
        };
        let app = self.name_of(first).await.unwrap_or_else(|| hw.class.clone());
        // The app's top-level children, with role and name.
        let mut children = Vec::new();
        for a in &apps {
            children.extend(self.children(a).await.unwrap_or_default());
        }
        let raws = join_all(children.iter().cloned().map(|c| self.raw(c, false))).await;
        let mut labels = Vec::new();
        let mut objs = Vec::new();
        let mut states = Vec::new();
        for r in raws.into_iter().flatten() {
            labels.push((r.role.clone(), Some(r.name.clone())));
            objs.push(r.obj);
            states.push(r.states);
        }
        let windows: Vec<usize> = (0..labels.len())
            .filter(|i| is_window_role(&labels[*i].0))
            .collect();
        let chosen = match windows.len() {
            0 => return Ok(None),
            1 => Some(windows[0]),
            _ => matching_window(&labels, &hw.title).or_else(|| {
                let active: Vec<usize> = windows
                    .iter()
                    .copied()
                    .filter(|i| states[*i].contains("active"))
                    .collect();
                (active.len() == 1).then(|| active[0])
            }),
        };
        let roots: Vec<ObjRef> = match chosen {
            Some(c) => {
                let keep = kept_beside_window(&labels, c);
                std::iter::once(objs[c].clone())
                    .chain(
                        objs.iter()
                            .enumerate()
                            .filter(|(i, _)| *i != c && keep[*i])
                            .map(|(_, o)| o.clone()),
                    )
                    .collect()
            }
            // Several windows and none matches: keep them all, as CUL does.
            None => windows.iter().map(|i| objs[*i].clone()).collect(),
        };
        Ok(Some(Picked {
            app,
            title: hw.title.clone(),
            roots,
        }))
    }

    /// The window to work in. On Hyprland, the compositor says which window is
    /// active (AT-SPI has no focus there); elsewhere the AT-SPI `active` state does.
    /// With `app`, the newest showing window of that app.
    pub async fn pick_window(&self, app: Option<&str>) -> Result<Option<Picked>> {
        if app.is_none()
            && let Some(hw) = crate::hypr::active_window()
        {
            return self.pick_hypr(&hw).await;
        }
        let wins = self.windows().await?;
        let want = |a: &str| {
            app.is_none_or(|x| a.eq_ignore_ascii_case(x) || a.to_lowercase().contains(&x.to_lowercase()))
        };
        let active = wins.iter().find(|(a, _, s, _)| want(a) && s.contains("active"));
        let chosen = active.or_else(|| {
            if app.is_some() {
                wins.iter()
                    .rev()
                    .find(|(a, _, s, _)| want(a) && s.contains("showing"))
                    .or_else(|| wins.iter().rev().find(|(a, ..)| want(a)))
            } else {
                None
            }
        });
        Ok(chosen.map(|(a, t, _, o)| Picked {
            app: a.clone(),
            title: t.clone(),
            roots: vec![o.clone()],
        }))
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

    pub fn resolve(&self, id: u64) -> Option<&ObjRef> {
        self.refs.get(&id)
    }

    /// Walk a window breadth-first, one batch of calls per level, and prune.
    pub async fn snapshot(&mut self, app: Option<&str>) -> Result<(Ui, Option<String>)> {
        let deadline = Instant::now() + self.deadline;
        let picked = timeout_at(deadline, self.pick_window(app))
            .await
            .map_err(|_| anyhow!("no answer from the accessibility bus within {:?}", self.deadline))??;
        let Some(Picked {
            app: app_name,
            title,
            roots,
        }) = picked
        else {
            if let Some(hw) = crate::hypr::active_window() {
                // A window without an accessibility tree, e.g. a terminal.
                let ui = Ui {
                    window: Some(hw.title.clone()),
                    app: Some(hw.class.clone()),
                    ..Ui::default()
                };
                return Ok((ui, Some(hw.class)));
            }
            return Ok((
                Ui {
                    window: None,
                    ..Ui::default()
                },
                None,
            ));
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
        let mut budget = 6000usize; // objects visited, shown or not
        let mut truncated = false;
        let this: &Self = self;
        while !level.is_empty() && budget > 0 {
            if Instant::now() >= deadline {
                truncated = true;
                break;
            }
            let take = level.len().min(budget);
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
                    Ok(Some(r)) => r,
                    Ok(None) => continue,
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
                // Hidden subtrees are skipped whole. The window root itself always counts.
                if !is_root && !raw.states.contains("showing") && !raw.states.contains("visible") {
                    continue;
                }
                if let (Some(r), Some(v)) = (raw.extents, view)
                    && outside(r, v)
                {
                    raw.states.insert("offscreen".into());
                }
                // A document or a scrolled pane clips what is inside it.
                let view = match raw.extents {
                    Some(r) if is_viewport(&raw.role) => Some(r),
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
                for c in kids {
                    next.push((c, child_depth, false, child_parent, view));
                }
            }
            level = next;
        }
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
                unavailable: false,
                files: BTreeSet::new(),
                terminal: None,
                context: truncated.then(|| format!("(tree cut off after {} ms)", self.deadline.as_millis())),
                // Set by the backend, which asks the compositor.
                terminal_in_front: false,
            },
            Some(app_name),
        ))
    }

    pub async fn do_click(&self, obj: &ObjRef) -> Result<()> {
        let p = self.proxy(obj, "org.a11y.atspi.Action").await?;
        let actions: Vec<(String, String, String)> = p
            .call("GetActions", &())
            .await
            .map_err(|_| anyhow!("no Action interface"))?;
        let pick = ["click", "press", "activate", "toggle", "open", "jump", "select"]
            .iter()
            .find_map(|want| actions.iter().position(|(n, _, _)| n.eq_ignore_ascii_case(want)))
            .or(if actions.is_empty() { None } else { Some(0) })
            .ok_or_else(|| anyhow!("node has no actions"))?;
        let _: bool = p.call("DoAction", &(pick as i32)).await?;
        Ok(())
    }

    pub async fn grab_focus(&self, obj: &ObjRef) -> Result<()> {
        let p = self.proxy(obj, "org.a11y.atspi.Component").await?;
        let _: bool = p.call("GrabFocus", &()).await?;
        Ok(())
    }

    pub async fn set_text(&self, obj: &ObjRef, text: &str) -> Result<bool> {
        let p = self.proxy(obj, "org.a11y.atspi.EditableText").await?;
        Ok(p.call("SetTextContents", &(text,)).await?)
    }

    /// `SetTextContents`, then read the text back for up to 1 s. Errors if
    /// the call failed or the toolkit answered false.
    pub async fn set_text_verified(&self, obj: &ObjRef, text: &str) -> Result<crate::atspi_verify::Outcome> {
        if !self.set_text(obj, text).await? {
            anyhow::bail!("EditableText rejected the new contents");
        }
        let acc = self.proxy(obj, ACC).await?;
        let role: String = acc.call("GetRoleName", &()).await.unwrap_or_default();
        let t = self.proxy(obj, "org.a11y.atspi.Text").await?;
        Ok(crate::atspi_verify::verify(&t, role == "password text", text).await)
    }

    /// Key events through AT-SPI's device controller. Works on X11 and on
    /// compositors that implement it; the caller verifies the effect anyway.
    pub async fn generate_key(&self, keysym: u32, kind: u32) -> Result<()> {
        let p = zbus::proxy::Builder::<Proxy>::new(&self.conn)
            .destination(REGISTRY)?
            .path("/org/a11y/atspi/registry/deviceeventcontroller")?
            .interface("org.a11y.atspi.DeviceEventController")?
            .cache_properties(zbus::proxy::CacheProperties::No)
            .build()
            .await?;
        // kind: 0 press, 1 release, 2 press+release, 3 string. keysym form uses kind 2 with "".
        let _: () = p
            .call("GenerateKeyboardEvent", &(keysym as i32, "", kind))
            .await?;
        Ok(())
    }
}

#[allow(dead_code)]
fn _unused(_: OwnedValue) {}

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
        assert_eq!(matching_window(&chromium, "PlanetScale - Chromium"), Some(1));
        assert_eq!(matching_window(&chromium, "planetscale - chromium"), Some(1));
        assert_eq!(matching_window(&chromium, "PlanetScale"), Some(1));
        assert_eq!(matching_window(&chromium, "Chromium"), None);
        assert_eq!(matching_window(&chromium, "Gmail"), None);
    }

    #[test]
    fn a_decorated_compositor_title_picks_the_frame_it_decorates() {
        let chromium = app_children(&[
            ("frame", "GitHub - Chromium"),
            ("frame", "PlanetScale - Chromium"),
        ]);
        assert_eq!(
            matching_window(&chromium, "PlanetScale - Chromium (Profile 1)"),
            Some(1)
        );
        let nested = app_children(&[("frame", "Docs"), ("frame", "Docs - Settings")]);
        assert_eq!(matching_window(&nested, "Docs - Settings (Profile 1)"), Some(1));
        let generic = app_children(&[("frame", "Settings"), ("frame", "Mail")]);
        assert_eq!(matching_window(&generic, "Docs - Settings (Profile 1)"), None);
        assert_eq!(matching_window(&generic, "Mailbox"), None);
    }

    #[test]
    fn an_exact_window_name_wins_over_a_substring_match() {
        let windows = app_children(&[("frame", "Docs"), ("frame", "Docs - Settings")]);
        assert_eq!(matching_window(&windows, "Docs"), Some(0));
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
        let chosen = matching_window(&chromium, "PlanetScale").unwrap();
        assert_eq!(
            kept_beside_window(&chromium, chosen),
            [false, true, true, true, true]
        );
    }

    #[test]
    fn one_window_is_never_narrowed() {
        let single = app_children(&[("frame", "PlanetScale - Chromium"), ("menu", "")]);
        assert_eq!(matching_window(&single, "PlanetScale"), None);
    }

    #[test]
    fn placeholder_text_is_dropped() {
        assert_eq!(readable_text("\u{fffc}\u{fffc} \n\u{fffc}"), "");
        assert_eq!(readable_text("Price \u{fffc}$5"), "Price $5");
        assert_eq!(readable_text("plain"), "plain");
        assert_eq!(readable_text(""), "");
    }
}
