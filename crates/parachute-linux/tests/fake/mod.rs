//! A scripted desktop: a private D-Bus daemon with an accessibility tree and Mutter's keyboard
//! interface, and a Hyprland socket. The backend under test runs in a process of its own (this
//! test binary again, see `driver` in `desktop.rs`), because all of it is found through
//! environment variables. Nothing here can reach a real window or keyboard.
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use zbus::zvariant::{ObjectPath, Value as Variant};

const ROOT: &str = "/org/a11y/atspi/accessible/root";
/// enabled + sensitive, showing, visible.
const BASE: u32 = (1 << 8) | (1 << 24) | (1 << 25) | (1 << 30);
pub const ACTIVE: u32 = 1 << 1;
pub const EDITABLE: u32 = 1 << 7;
pub const FOCUSED: u32 = 1 << 12;

/// One accessible object.
#[derive(Clone, Default)]
pub struct Node {
    pub role: String,
    pub name: String,
    pub children: Vec<String>,
    pub text: Option<String>,
    pub states: u32,
    pub rect: Option<(i32, i32, i32, i32)>,
    pub actions: Vec<String>,
}

/// What the scripted app does with a call.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Act {
    /// Do it and say so.
    Normal,
    /// Do nothing and answer `false`.
    False,
    /// Do nothing and answer with this D-Bus error (the last part of its name).
    Fail(&'static str),
    /// Never answer.
    Hang,
    /// Do it, but answer only after this many milliseconds.
    Late(u64),
}

type Hook = Box<dyn FnMut(&mut World, &str, &str) -> Act + Send>;

/// Everything the scripted programs show, and what reached them.
pub struct World {
    pub tree: HashMap<String, Node>,
    /// The apps' root objects. One that starts with `/aux` is on a bus connection of its own.
    pub apps: Vec<String>,
    pub focus: String,
    pub caret: i32,
    /// Hyprland's windows, and which one is in front.
    pub windows: Vec<Value>,
    pub active: Option<usize>,
    /// Keys and actions, as they arrived.
    pub log: Vec<String>,
    /// Called before each call is handled: (object, method).
    pub on_call: Option<Hook>,
    /// Called with each request to Hyprland; `Some` replaces the answer.
    #[allow(clippy::type_complexity)]
    pub on_hypr: Option<Box<dyn FnMut(&mut World, &str) -> Option<Vec<u8>> + Send>>,
}

impl World {
    pub fn node(&mut self, path: &str, role: &str, name: &str, children: &[&str]) -> &mut Node {
        self.tree.insert(
            path.into(),
            Node {
                role: role.into(),
                name: name.into(),
                children: children.iter().map(|c| c.to_string()).collect(),
                actions: vec!["click".into()],
                ..Node::default()
            },
        );
        self.tree.get_mut(path).unwrap()
    }
    pub fn input(&mut self, path: &str, name: &str, text: &str) {
        let n = self.node(path, "entry", name, &[]);
        n.text = Some(text.into());
        n.states = EDITABLE;
        n.actions = vec!["activate".into()];
    }
    pub fn text(&self, path: &str) -> &str {
        self.tree[path].text.as_deref().unwrap()
    }
    pub fn add_child(&mut self, parent: &str, child: &str) {
        self.tree.get_mut(parent).unwrap().children.push(child.into());
    }
    pub fn front(&self) -> &str {
        self.active
            .map_or("", |a| self.windows[a]["title"].as_str().unwrap())
    }
    /// The keys that were pressed, each with the window that got it: `Notes:29`.
    pub fn presses(&self) -> Vec<String> {
        let downs = self.log.iter().filter_map(|l| l.strip_prefix("down "));
        downs.map(String::from).collect()
    }
    fn call_hook(&mut self, path: &str, method: &str) -> Act {
        let Some(mut hook) = self.on_call.take() else {
            return Act::Normal;
        };
        let act = hook(self, path, method);
        self.on_call = Some(hook);
        act
    }
}

pub fn window(address: &str, title: &str, class: &str, pid: u32) -> Value {
    json!({"address": address, "title": title, "class": class, "pid": pid, "mapped": true,
           "hidden": false, "at": [100, 80], "size": [900, 600]})
}

pub struct Desktop {
    pub dir: PathBuf,
    daemon: Child,
    address: String,
    pub world: Arc<Mutex<World>>,
    pub hyprland: bool,
    pub env: Vec<(String, String)>,
    pub app: Option<String>,
    _rt: tokio::runtime::Runtime,
}

impl Drop for Desktop {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// What the backend reported.
pub struct Report {
    pub json: Value,
    pub elapsed: Duration,
}

impl Report {
    pub fn ok(&self) -> bool {
        self.json["ok"] == true
    }
    /// The runtime's reason, e.g. `"timeout"` or `{"dispatch":"denied"}` as `denied`.
    pub fn reason(&self) -> &str {
        let r = &self.json["reason"];
        r.as_str().or(r["dispatch"].as_str()).unwrap_or("")
    }
    pub fn names(&self) -> Vec<&str> {
        let nodes = self.json["nodes"].as_array().unwrap();
        nodes.iter().map(|n| n["name"].as_str().unwrap()).collect()
    }
}

/// The editor "Notes" (fields Old and New, button Go) in front of a "Calendar" of another
/// process. `None` (skip) without a dbus-daemon.
pub fn desktop(name: &str) -> Option<Desktop> {
    // A socket path must stay under 108 bytes, so it is not in the target folder.
    let base = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, Into::into);
    let dir = base.join(format!("parachute-fake-{name}-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("hypr/f")).unwrap();
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    let bus = format!("--address=unix:path={}", dir.join("bus").display());
    let spawned = Command::new("dbus-daemon")
        .args(["--session", "--nofork", "--print-address=1", &bus])
        .stdout(Stdio::piped())
        .spawn();
    let Ok(mut daemon) = spawned else {
        eprintln!("skipped: dbus-daemon is not installed");
        let _ = std::fs::remove_dir_all(&dir);
        return None;
    };
    let mut address = String::new();
    BufReader::new(daemon.stdout.take().unwrap())
        .read_line(&mut address)
        .unwrap();
    let address = address.trim().to_string();

    let me = std::process::id();
    let mut world = World {
        tree: HashMap::new(),
        apps: vec!["/app".into()],
        focus: "/old".into(),
        caret: 2,
        windows: vec![
            window("0x1", "Notes", "editor", me),
            window("0x2", "Calendar", "calendar", 4_000_001),
        ],
        active: Some(0),
        log: Vec::new(),
        on_call: None,
        on_hypr: None,
    };
    world.node("/app", "application", "editor", &["/notes"]);
    world
        .node("/notes", "frame", "Notes", &["/old", "/new", "/go"])
        .states = ACTIVE;
    world.input("/old", "Old", "abcd");
    world.input("/new", "New", "xyz");
    world.node("/go", "push button", "Go", &[]);
    let world = Arc::new(Mutex::new(world));

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(serve_bus(&address, world.clone()));
    serve_hyprland(&dir.join("hypr/f"), world.clone());
    Some(Desktop {
        dir,
        daemon,
        address,
        world,
        hyprland: true,
        env: Vec::new(),
        app: None,
        _rt: rt,
    })
}

impl Desktop {
    pub fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().unwrap()
    }
    pub fn dir(&self) -> &Path {
        &self.dir
    }
    pub fn env(&mut self, name: &str, value: &str) {
        self.env.push((name.into(), value.into()));
    }
    /// An installed app, for `open`.
    pub fn install(&self, id: &str, text: &str) {
        let apps = self.dir.join("data/applications");
        std::fs::create_dir_all(&apps).unwrap();
        std::fs::write(
            apps.join(format!("{id}.desktop")),
            format!("[Desktop Entry]\n{text}\n"),
        )
        .unwrap();
    }
    /// Runs one step, then a goal that holds whenever a window can be read.
    pub fn step(&self, step: Value) -> Report {
        self.run(
            vec![step],
            json!({"any": [{"window": "x"}, {"not": {"window": "x"}}]}),
        )
    }
    pub fn run(&self, steps: Vec<Value>, goal: Value) -> Report {
        let program = json!({"version": 1, "steps": steps, "goal": goal}).to_string();
        let start = Instant::now();
        let mut c = Command::new(std::env::current_exe().unwrap());
        c.args(["driver", "--exact", "--nocapture", "--test-threads=1"])
            .env_clear()
            .current_dir(&self.dir)
            .env("FAKE_PROGRAM", program)
            .env("PARACHUTE_NO_UINPUT", "1")
            .env("HOME", &self.dir)
            .env("PATH", self.dir.join("bin"))
            .env("LANG", "C.UTF-8")
            .env("XDG_DATA_DIRS", self.dir.join("data"))
            .env("XDG_RUNTIME_DIR", &self.dir)
            .env("DBUS_SESSION_BUS_ADDRESS", &self.address)
            .envs(self.app.iter().map(|a| ("FAKE_APP", a)))
            .envs(self.env.iter().map(|(k, v)| (k, v)));
        if self.hyprland {
            c.env("HYPRLAND_INSTANCE_SIGNATURE", "f");
        } else {
            // Without this the live instance would be found by looking.
            let _ = std::fs::remove_dir_all(self.dir.join("hypr"));
        }
        let mut child = c.stdout(Stdio::piped()).spawn().unwrap();
        let mut out = child.stdout.take().unwrap();
        let read = std::thread::spawn(move || {
            let mut text = String::new();
            let _ = out.read_to_string(&mut text);
            text
        });
        while child.try_wait().unwrap().is_none() {
            if start.elapsed() > Duration::from_secs(25) {
                let _ = child.kill();
                let _ = child.wait();
                panic!("the backend was still blocked after 25 s; {:?}", self.world().log);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let out = read.join().unwrap();
        let line = out.lines().find_map(|l| l.split_once("REPORT ").map(|(_, j)| j));
        let json = serde_json::from_str(line.unwrap_or_else(|| panic!("no report: {out}"))).unwrap();
        Report {
            json,
            elapsed: start.elapsed(),
        }
    }
}

// --- D-Bus ----------------------------------------------------------------------------------

async fn serve_bus(address: &str, world: Arc<Mutex<World>>) {
    let connect = || async {
        zbus::connection::Builder::address(address)
            .unwrap()
            .build()
            .await
            .unwrap()
    };
    let (main, aux) = (connect().await, connect().await);
    let names = [
        main.unique_name().unwrap().to_string(),
        aux.unique_name().unwrap().to_string(),
    ];
    for conn in [&main, &aux] {
        let mut calls = zbus::MessageStream::from(conn);
        let (conn, world, names, address) = (conn.clone(), world.clone(), names.clone(), address.to_string());
        tokio::spawn(async move {
            use futures_util::StreamExt;
            while let Some(Ok(m)) = calls.next().await {
                if m.message_type() == zbus::message::Type::MethodCall {
                    answer(&conn, &m, &world, &names, &address).await;
                }
            }
        });
    }
    for name in [
        "org.a11y.Bus",
        "org.a11y.atspi.Registry",
        "org.gnome.Mutter.RemoteDesktop",
    ] {
        main.request_name(name).await.unwrap();
    }
}

async fn answer(
    conn: &zbus::Connection,
    m: &zbus::Message,
    world: &Arc<Mutex<World>>,
    names: &[String; 2],
    address: &str,
) {
    let h = m.header();
    let path = h.path().map(|p| p.to_string()).unwrap_or_default();
    let mut method = h.member().map(|m| m.to_string()).unwrap_or_default();
    let body = m.body();
    if method == "Get" {
        let (_, property): (String, String) = body.deserialize().unwrap();
        method = property;
    }
    let act = world.lock().unwrap().call_hook(&path, &method);
    match act {
        Act::Hang => return,
        Act::Fail(name) => {
            let name = format!("org.freedesktop.DBus.Error.{name}");
            let _ = conn.reply_error(&h, name.as_str(), &"scripted").await;
            return;
        }
        Act::False => {
            world.lock().unwrap().log.push(format!("{method} {path} refused"));
            let _ = conn.reply(&h, &false).await;
            return;
        }
        Act::Normal | Act::Late(_) => {}
    }
    let on = |p: &str| {
        (
            names[usize::from(p.starts_with("/aux"))].clone(),
            ObjectPath::try_from(p.to_string()).unwrap(),
        )
    };
    let node = world.lock().unwrap().tree.get(&path).cloned();
    let known = node.is_some();
    let node = node.unwrap_or_default();
    macro_rules! reply {
        ($v:expr) => {{
            if let Act::Late(ms) = act {
                tokio::time::sleep(Duration::from_millis(ms)).await;
            }
            let _ = conn.reply(&h, &$v).await;
        }};
    }
    let act_on = |what: String| world.lock().unwrap().log.push(what);
    match method.as_str() {
        "GetAddress" => reply!(address),
        "Set" | "Start" => reply!(()),
        "CreateSession" => reply!(ObjectPath::try_from("/session").unwrap()),
        "NotifyKeyboardKeycode" => {
            let (code, down): (u32, bool) = body.deserialize().unwrap();
            {
                let mut w = world.lock().unwrap();
                let line = format!("{} {}:{code}", if down { "down" } else { "up" }, w.front());
                w.log.push(line);
            }
            reply!(());
        }
        "GenerateKeyboardEvent" => {
            let (code, _, kind): (i32, String, u32) = body.deserialize().unwrap();
            act_on(format!("atspi key {code} kind {kind}"));
            reply!(());
        }
        "GetChildren" if path == ROOT => {
            let apps = world.lock().unwrap().apps.clone();
            reply!(apps.iter().map(|p| on(p)).collect::<Vec<_>>());
        }
        "ToolkitName" => reply!(Variant::from("fake")),
        _ if !known => {
            let _ = conn
                .reply_error(&h, "org.freedesktop.DBus.Error.UnknownObject", &"no such object")
                .await;
        }
        "GetChildren" => reply!(node.children.iter().map(|p| on(p)).collect::<Vec<_>>()),
        "Name" => reply!(Variant::from(node.name)),
        "Parent" => {
            let parent = {
                let w = world.lock().unwrap();
                w.tree
                    .iter()
                    .find(|(_, n)| n.children.contains(&path))
                    .map(|(p, _)| p.clone())
            };
            let (bus, parent) = on(parent.as_deref().unwrap_or("/org/a11y/atspi/null"));
            reply!(Variant::from((bus, parent)));
        }
        "GetRoleName" => reply!(node.role),
        "GetState" => {
            let focused = world.lock().unwrap().focus == path;
            reply!(vec![BASE | node.states | if focused { FOCUSED } else { 0 }, 0u32]);
        }
        "GetInterfaces" => {
            let mut all = vec!["org.a11y.atspi.Action"];
            if node.text.is_some() {
                all.extend(["org.a11y.atspi.Text", "org.a11y.atspi.EditableText"]);
            }
            reply!(all);
        }
        "GetExtents" => {
            let (x, y, w, height) = node.rect.unwrap_or((10, 10, 40, 20));
            reply!(((x, y, w, height),));
        }
        "GetText" => {
            let (from, to): (i32, i32) = body.deserialize().unwrap();
            let text = node.text.unwrap_or_default();
            let to = if to < 0 { usize::MAX } else { to as usize };
            reply!(text.chars().take(to).skip(from as usize).collect::<String>());
        }
        "CaretOffset" => {
            let caret = world.lock().unwrap().caret;
            reply!(Variant::from(caret));
        }
        "CharacterCount" => reply!(Variant::from(node.text.unwrap_or_default().chars().count() as i32)),
        "GetActions" => {
            let all: Vec<_> = node.actions.iter().map(|a| (a.as_str(), "", "")).collect();
            reply!(all);
        }
        "DoAction" => {
            let i: i32 = body.deserialize().unwrap();
            act_on(format!("action {path} {}", node.actions[i as usize]));
            reply!(true);
        }
        "GrabFocus" => {
            act_on(format!("focus {path}"));
            world.lock().unwrap().focus = path.clone();
            reply!(true);
        }
        "SetTextContents" => {
            let text: String = body.deserialize().unwrap();
            world.lock().unwrap().tree.get_mut(&path).unwrap().text = Some(text);
            reply!(true);
        }
        "DeleteText" => {
            let (from, to): (i32, i32) = body.deserialize().unwrap();
            let old: Vec<char> = node.text.unwrap_or_default().chars().collect();
            let kept = old[..from as usize].iter().chain(&old[to as usize..]).collect();
            world.lock().unwrap().tree.get_mut(&path).unwrap().text = Some(kept);
            reply!(true);
        }
        "InsertText" => {
            // As the interface says: the length is in bytes.
            let (at, text, bytes): (i32, String, i32) = body.deserialize().unwrap();
            let cut = text.as_bytes().get(..bytes as usize).unwrap_or(text.as_bytes());
            let old: Vec<char> = node.text.unwrap_or_default().chars().collect();
            let mut new: String = old[..at as usize].iter().collect();
            new.push_str(&String::from_utf8_lossy(cut));
            new.extend(&old[at as usize..]);
            act_on(format!("insert {path}"));
            world.lock().unwrap().tree.get_mut(&path).unwrap().text = Some(new);
            reply!(true);
        }
        _ => {
            let _ = conn
                .reply_error(&h, "org.freedesktop.DBus.Error.UnknownMethod", &"not scripted")
                .await;
        }
    }
}

// --- Hyprland -------------------------------------------------------------------------------

fn serve_hyprland(dir: &Path, world: Arc<Mutex<World>>) {
    let requests = UnixListener::bind(dir.join(".socket.sock")).unwrap();
    let events = UnixListener::bind(dir.join(".socket2.sock")).unwrap();
    std::thread::spawn(move || events.incoming().flatten().collect::<Vec<_>>());
    std::thread::spawn(move || {
        for mut s in requests.incoming().flatten() {
            let mut q = String::new();
            if s.read_to_string(&mut q).is_err() {
                continue;
            }
            let reply = {
                let mut w = world.lock().unwrap();
                let mut hook = w.on_hypr.take();
                let special = hook.as_mut().and_then(|h| h(&mut w, &q));
                w.on_hypr = hook;
                special.unwrap_or_else(|| usual_answer(&mut w, &q))
            };
            let _ = s.write_all(&reply);
        }
    });
}

fn usual_answer(w: &mut World, q: &str) -> Vec<u8> {
    match q {
        "j/clients" => Value::from(w.windows.clone()).to_string(),
        "j/activewindow" => w.active.map_or("{}".into(), |a| w.windows[a].to_string()),
        "j/status" => r#"{"configProvider":"hyprlang"}"#.into(),
        _ => {
            w.log.push(q.to_string());
            if let Some((_, address)) = q.split_once("focuswindow address:") {
                w.active = w.windows.iter().position(|x| x["address"] == address);
            }
            "ok".into()
        }
    }
    .into_bytes()
}
