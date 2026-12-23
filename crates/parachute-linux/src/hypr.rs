// SPDX-License-Identifier: Apache-2.0 AND MIT
// Parachute's Hyprland IPC client. The instance discovery
// (infer_instance_signature, instance_candidate, select_instance), the
// client/monitor structs and CaptureLayout::map_bounds, the [[BATCH]] reply
// accounting and their tests are adapted from agent-sh/computer-use-linux
// 7767c18, src/windowing/backends/hyprland.rs, Copyright (c) 2026 Avi Fenesh,
// MIT. See NOTICE at the repository root.

//! A minimal Hyprland IPC client over its UNIX sockets (not hyprland-rs,
//! which is GPL). Only the typed dispatchers in [`Dispatch`] can be sent.
use crate::hypr_lua::{Dispatch, Provider, parse_provider};
use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant, SystemTime};

fn runtime_dir() -> Option<PathBuf> {
    if let Some(v) = std::env::var_os("XDG_RUNTIME_DIR") {
        return Some(PathBuf::from(v));
    }
    let uid = std::fs::metadata("/proc/self").ok()?.uid();
    Some(PathBuf::from(format!("/run/user/{uid}")))
}

/// The running instance: `HYPRLAND_INSTANCE_SIGNATURE`, or, when that is
/// missing (started from systemd, SSH or another terminal), the live
/// instance found under `$XDG_RUNTIME_DIR/hypr`. A signature left over from a compositor that
/// is gone (a tmux session outlives a Hyprland restart) is replaced by the live one.
pub fn instance_dir() -> Option<PathBuf> {
    let hypr = runtime_dir()?.join("hypr");
    let named = std::env::var("HYPRLAND_INSTANCE_SIGNATURE")
        .ok()
        .filter(|v| !v.trim().is_empty());
    let wayland = std::env::var("WAYLAND_DISPLAY").ok();
    choose_instance(&hypr, named.as_deref(), wayland.as_deref())
}

fn choose_instance(hypr: &Path, named: Option<&str>, wayland: Option<&str>) -> Option<PathBuf> {
    let live = live_instances(hypr, wayland);
    let Some(named) = named else {
        return select_instance(live).map(|c| hypr.join(c.signature));
    };
    let dir = hypr.join(named);
    if is_live(&dir) {
        return Some(dir);
    }
    // Never guess between seats: only our own display's instance, or the only one there is.
    let only = live.len() == 1;
    match select_instance(live) {
        Some(c) if only || c.wayland_display_matches => Some(hypr.join(c.signature)),
        _ => Some(dir),
    }
}

/// Its socket is there and, if its lock file names a process, that process runs.
fn is_live(dir: &Path) -> bool {
    dir.join(".socket.sock").exists()
        && std::fs::read_to_string(dir.join("hyprland.lock")).map_or(true, |lock| {
            let pid = lock.lines().next().unwrap_or("").trim();
            !pid.is_empty() && Path::new("/proc").join(pid).exists()
        })
}

pub fn socket() -> Option<PathBuf> {
    let p = instance_dir()?.join(".socket.sock");
    p.exists().then_some(p)
}

pub fn detected() -> bool {
    socket().is_some()
}

#[derive(Debug)]
struct InstanceCandidate {
    signature: String,
    wayland_display_matches: bool,
    modified: SystemTime,
}

fn live_instances(hypr: &Path, wayland: Option<&str>) -> Vec<InstanceCandidate> {
    let Ok(dirs) = std::fs::read_dir(hypr) else {
        return Vec::new();
    };
    dirs.filter_map(|e| {
        let path = e.ok()?.path();
        let sig = path.file_name()?.to_string_lossy().into_owned();
        instance_candidate(&path, sig, wayland)
    })
    .collect()
}

/// A directory counts if its `.socket.sock` is a socket and the PID in its
/// `hyprland.lock` is alive.
fn instance_candidate(path: &Path, signature: String, wayland: Option<&str>) -> Option<InstanceCandidate> {
    let sock = path.join(".socket.sock").metadata().ok()?;
    if !sock.file_type().is_socket() {
        return None;
    }
    let lock = std::fs::read_to_string(path.join("hyprland.lock")).ok()?;
    let mut lines = lock.lines();
    let pid = lines.next()?.trim();
    if pid.is_empty() || !Path::new("/proc").join(pid).exists() {
        return None;
    }
    let lock_display = lines.next().map(str::trim).filter(|v| !v.is_empty());
    Some(InstanceCandidate {
        signature,
        wayland_display_matches: wayland.is_some() && lock_display == wayland,
        modified: sock.modified().unwrap_or(SystemTime::UNIX_EPOCH),
    })
}

/// Prefer the instance that owns our `WAYLAND_DISPLAY`, then the newest.
fn select_instance(c: Vec<InstanceCandidate>) -> Option<InstanceCandidate> {
    c.into_iter()
        .max_by_key(|c| (c.wayland_display_matches, c.modified))
}

/// How long one request to the compositor may take.
const IPC_TIMEOUT: Duration = Duration::from_millis(1500);

fn request_at(path: &Path, cmd: &str) -> Result<String> {
    request_within(path, cmd, IPC_TIMEOUT)
}

/// One request, answered in full within `limit`. A window title may hold any bytes, so the
/// reply is not required to be UTF-8.
fn request_within(path: &Path, cmd: &str, limit: Duration) -> Result<String> {
    let end = Instant::now() + limit;
    // A zero timeout would mean "wait forever" to the socket.
    let left = || {
        end.saturating_duration_since(Instant::now())
            .max(Duration::from_millis(1))
    };
    let mut s = UnixStream::connect(path).with_context(|| format!("connect {}", path.display()))?;
    s.set_write_timeout(Some(left()))?;
    s.write_all(cmd.as_bytes())?;
    // Close our half so the reply never waits on the read timeout.
    let _ = s.shutdown(std::net::Shutdown::Write);
    let mut out = Vec::new();
    let mut chunk = [0u8; 16 * 1024];
    loop {
        s.set_read_timeout(Some(left()))?;
        match s.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => out.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e).context("no answer from Hyprland"),
        }
        if Instant::now() >= end {
            bail!("Hyprland's answer took longer than {} ms", limit.as_millis());
        }
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

fn request(cmd: &str) -> Result<String> {
    request_at(&socket().context("not a Hyprland session")?, cmd)
}

pub fn query(what: &str) -> Result<Value> {
    Ok(serde_json::from_str(request(&format!("j/{what}"))?.trim())?)
}

// --- config manager ---------------------------------------------------------

static PROVIDER: Mutex<Option<Provider>> = Mutex::new(None);

/// Which config manager the session runs, probed once with `j/status` (not
/// `systeminfo`, which runs `lspci` on the compositor's loop) and cached. A
/// probe that cannot reach the compositor is not cached.
pub fn provider() -> Provider {
    if let Some(p) = *PROVIDER.lock().unwrap() {
        return p;
    }
    match request("j/status") {
        Ok(reply) => {
            let p = parse_provider(&reply);
            *PROVIDER.lock().unwrap() = Some(p);
            p
        }
        Err(_) => Provider::Hyprlang,
    }
}

/// Forget the cached probe: `hyprctl reload full-reset` can switch managers.
pub fn forget_provider() {
    *PROVIDER.lock().unwrap() = None;
}

/// True if the manager changed since `was` (re-probes).
fn provider_moved(was: Provider) -> bool {
    forget_provider();
    provider() != was
}

/// Run one dispatcher. Hyprland answers `ok`; anything else is an error.
/// On a failure the provider is re-probed, and the call is retried once if
/// the session switched config managers under us.
pub fn dispatch(d: &Dispatch) -> Result<()> {
    let was = provider();
    let send = |p: Provider| -> Result<()> {
        let out = request(&format!("/dispatch {}", d.render(p)?))?;
        if out.trim() != "ok" {
            bail!("hyprland {}: {}", d.name(), out.trim());
        }
        Ok(())
    };
    match send(was) {
        Ok(()) => Ok(()),
        Err(e) if provider_moved(was) => send(provider()).map_err(|e2| e2.context(format!("{e:#}"))),
        Err(e) => Err(e),
    }
}

/// Split a `[[BATCH]]` reply into one answer per command. Hyprland joins
/// the answers with `"\n\n\n"`; an empty reply is no answers.
pub fn split_batch_reply(reply: &str) -> Vec<String> {
    if reply.trim().is_empty() {
        return Vec::new();
    }
    reply.split("\n\n\n").map(|r| r.trim().to_string()).collect()
}

/// What a batch did, read from its replies. Only a complete answer says what
/// ran: a short reply (the stream closed early) leaves the rest unknown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchOutcome {
    pub replies: Vec<String>,
    pub expected: usize,
}

impl BatchOutcome {
    pub fn complete(&self) -> bool {
        self.replies.len() == self.expected
    }
    pub fn all_ok(&self) -> bool {
        self.complete() && self.replies.iter().all(|r| r == "ok")
    }
    /// How many leading commands were confirmed `ok`.
    pub fn confirmed(&self) -> usize {
        self.replies.iter().take_while(|r| *r == "ok").count()
    }
    pub fn none_ran(&self) -> bool {
        self.complete() && self.replies.iter().all(|r| r != "ok")
    }
}

fn batch_request(p: Provider, ds: &[Dispatch]) -> Result<String> {
    let parts = ds
        .iter()
        .map(|d| Ok(format!("dispatch {}", d.render(p)?)))
        .collect::<Result<Vec<_>>>()?;
    Ok(format!("[[BATCH]]{}", parts.join(" ; ")))
}

fn batch_at(path: &Path, p: Provider, ds: &[Dispatch]) -> Result<BatchOutcome> {
    let reply = request_at(path, &batch_request(p, ds)?)?;
    Ok(BatchOutcome {
        replies: split_batch_reply(&reply),
        expected: ds.len(),
    })
}

/// Send several dispatchers in one request. Hyprland runs a batch inside
/// one event-loop step, so nothing of the user's lands between them. It runs
/// every command even after one fails; read the outcome per command.
pub fn batch(ds: &[Dispatch]) -> Result<BatchOutcome> {
    if ds.is_empty() {
        return Ok(BatchOutcome {
            replies: vec![],
            expected: 0,
        });
    }
    let path = socket().context("not a Hyprland session")?;
    let was = provider();
    let out = batch_at(&path, was, ds)?;
    // Retry only when nothing ran and the manager changed.
    if out.none_ran() && provider_moved(was) {
        return batch_at(&path, provider(), ds);
    }
    Ok(out)
}

// --- windows ------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct Client {
    address: String,
    mapped: Option<bool>,
    hidden: Option<bool>,
    at: Option<[i32; 2]>,
    size: Option<[u32; 2]>,
    monitor: Option<i32>,
    workspace: Option<ClientWorkspace>,
    class: Option<String>,
    title: Option<String>,
    pid: Option<i64>,
    xwayland: Option<bool>,
    #[serde(rename = "focusHistoryID")]
    focus_history_id: Option<i32>,
    #[serde(rename = "stableId")]
    stable_id: Option<Value>,
}

#[derive(Debug, Deserialize)]
struct ClientWorkspace {
    id: Option<i32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Window {
    /// `0x…`; select it with `address:0x…`.
    pub address: String,
    pub class: String,
    pub title: String,
    pub pid: u32,
    /// Global logical position and size.
    pub at: Option<[i32; 2]>,
    pub size: Option<[u32; 2]>,
    pub workspace: Option<i32>,
    pub monitor: Option<i32>,
    pub xwayland: bool,
    /// What `grim -T` and toplevel capture name the window by.
    pub stable_id: Option<String>,
    /// 0 is the focused window.
    pub focus_history_id: Option<i32>,
}

impl Window {
    pub fn selector(&self) -> String {
        format!("address:{}", self.address)
    }
}

fn window(c: Client) -> Option<Window> {
    if c.address == "0x0" || c.mapped == Some(false) || c.hidden == Some(true) {
        return None;
    }
    Some(Window {
        address: c.address,
        class: c.class.unwrap_or_default(),
        title: c.title.unwrap_or_default(),
        pid: c.pid.and_then(|p| u32::try_from(p).ok()).unwrap_or(0),
        at: c.at,
        size: c.size,
        workspace: c.workspace.and_then(|w| w.id),
        monitor: c.monitor,
        xwayland: c.xwayland.unwrap_or(false),
        stable_id: match c.stable_id {
            Some(Value::String(s)) => Some(s),
            Some(Value::Number(n)) => Some(n.to_string()),
            _ => None,
        },
        focus_history_id: c.focus_history_id,
    })
}

pub fn parse_clients(json: &str) -> Vec<Window> {
    serde_json::from_str::<Vec<Client>>(json.trim())
        .map(|cs| cs.into_iter().filter_map(window).collect())
        .unwrap_or_default()
}

/// The focused window; `Ok(None)` when the compositor says there is none (an empty workspace).
/// An error means it could not be asked, which says nothing about the desktop.
pub fn active_within(limit: Duration) -> Result<Option<Window>> {
    let path = socket().context("not a Hyprland session")?;
    parse_active(&request_within(&path, "j/activewindow", limit)?)
}

fn parse_active(reply: &str) -> Result<Option<Window>> {
    let v: Value = serde_json::from_str(reply.trim()).context("j/activewindow")?;
    if v.as_object().is_some_and(serde_json::Map::is_empty) {
        return Ok(None);
    }
    Ok(window(serde_json::from_value(v)?))
}

/// Every open window. An error is not "no windows".
pub fn clients_within(limit: Duration) -> Result<Vec<Window>> {
    let path = socket().context("not a Hyprland session")?;
    let reply = request_within(&path, "j/clients", limit)?;
    let all: Vec<Client> = serde_json::from_str(reply.trim()).context("j/clients")?;
    Ok(all.into_iter().filter_map(window).collect())
}

/// [`active_within`] for callers that only show things: no answer reads as no window.
pub fn active_window() -> Option<Window> {
    active_within(IPC_TIMEOUT).ok().flatten()
}

/// [`clients_within`] for callers that only show things: no answer reads as no windows.
pub fn clients() -> Vec<Window> {
    clients_within(IPC_TIMEOUT).unwrap_or_default()
}

#[derive(Debug, Clone, Deserialize)]
pub struct Monitor {
    pub id: i32,
    pub x: i32,
    pub y: i32,
    pub scale: f64,
}

pub fn monitors() -> Vec<Monitor> {
    request("j/monitors")
        .ok()
        .and_then(|r| serde_json::from_str(r.trim()).ok())
        .unwrap_or_default()
}

/// Maps global logical coordinates to capture pixels: relative to the
/// monitors' smallest origin, at the largest scale (never below 1, since
/// screen capture never renders below scale 1).
#[derive(Debug, Clone, Copy)]
pub struct CaptureLayout {
    origin_x: i32,
    origin_y: i32,
    scale: f64,
}

impl CaptureLayout {
    pub fn from_monitors(monitors: &[Monitor]) -> Option<Self> {
        let first = monitors.first()?;
        if monitors.iter().any(|m| !m.scale.is_finite() || m.scale <= 0.0) {
            return None;
        }
        Some(Self {
            origin_x: monitors.iter().map(|m| m.x).min().unwrap_or(first.x),
            origin_y: monitors.iter().map(|m| m.y).min().unwrap_or(first.y),
            scale: monitors.iter().map(|m| m.scale.max(1.0)).fold(1.0, f64::max),
        })
    }

    /// Edges round outward, so a crop never cuts the window.
    pub fn map_bounds(&self, at: [i32; 2], size: [u32; 2]) -> Option<([i32; 2], [u32; 2])> {
        if size[0] == 0 || size[1] == 0 {
            return None;
        }
        let left = ((i64::from(at[0]) - i64::from(self.origin_x)) as f64 * self.scale).floor();
        let top = ((i64::from(at[1]) - i64::from(self.origin_y)) as f64 * self.scale).floor();
        let right =
            ((i64::from(at[0]) + i64::from(size[0]) - i64::from(self.origin_x)) as f64 * self.scale).ceil();
        let bottom =
            ((i64::from(at[1]) + i64::from(size[1]) - i64::from(self.origin_y)) as f64 * self.scale).ceil();
        let fits = |v: f64| v.is_finite() && v >= f64::from(i32::MIN) && v <= f64::from(i32::MAX);
        if !fits(left)
            || !fits(top)
            || !right.is_finite()
            || !bottom.is_finite()
            || right <= left
            || bottom <= top
            || right - left > f64::from(u32::MAX)
            || bottom - top > f64::from(u32::MAX)
        {
            return None;
        }
        Some((
            [left as i32, top as i32],
            [(right - left) as u32, (bottom - top) as u32],
        ))
    }
}

// --- events -------------------------------------------------------------------

/// Events that mean the screen may have changed.
const WAKE_EVENTS: &[&str] = &[
    "activewindowv2",
    "openwindow",
    "closewindow",
    "windowtitlev2",
    "workspacev2",
];

/// A reader on `.socket2.sock`. Events are wake-ups only, never evidence:
/// the runtime re-reads the screen after one. Hyprland drops a client that
/// lets its queue fill, so a thread drains the socket continuously.
pub struct Events {
    rx: Receiver<String>,
    /// The reader's socket, to end it with.
    stream: UnixStream,
}

/// Ends the reader thread, which otherwise lives until the next window event.
impl Drop for Events {
    fn drop(&mut self) {
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
    }
}

impl Events {
    pub fn open() -> Option<Events> {
        let path = instance_dir()?.join(".socket2.sock");
        let stream = UnixStream::connect(path).ok()?;
        let reader = stream.try_clone().ok()?;
        let (tx, rx) = channel();
        std::thread::Builder::new()
            .name("hypr-events".into())
            .spawn(move || {
                for line in BufReader::new(reader).lines() {
                    let Ok(line) = line else { return };
                    let name = line.split(">>").next().unwrap_or("");
                    if WAKE_EVENTS.contains(&name) && tx.send(line).is_err() {
                        return; // the backend is gone
                    }
                }
            })
            .ok()?;
        Some(Events { rx, stream })
    }

    /// Wait up to `timeout` for an event; drain the rest. True if one came.
    pub fn wait(&self, timeout: Duration) -> bool {
        let got = match self.rx.recv_timeout(timeout) {
            Ok(_) => true,
            Err(RecvTimeoutError::Timeout) => false,
            Err(RecvTimeoutError::Disconnected) => {
                std::thread::sleep(timeout);
                false
            }
        };
        while self.rx.try_recv().is_ok() {}
        got
    }

    /// Forget events that arrived before now (e.g. caused by our own action
    /// before the runtime's fresh read).
    pub fn clear(&self) {
        while self.rx.try_recv().is_ok() {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hypr_lua::KeyState;

    #[test]
    fn splits_batch_replies() {
        assert_eq!(split_batch_reply("ok\n\n\nok"), vec!["ok", "ok"]);
        assert_eq!(split_batch_reply(""), Vec::<String>::new());
        let o = BatchOutcome {
            replies: split_batch_reply("ok\n\n\nerror: gone\n"),
            expected: 2,
        };
        assert!(o.complete() && !o.all_ok() && !o.none_ran());
        assert_eq!(o.confirmed(), 1);
        let short = BatchOutcome {
            replies: split_batch_reply("ok"),
            expected: 3,
        };
        assert!(!short.complete() && !short.all_ok());
        let refused = BatchOutcome {
            replies: split_batch_reply("error: a\n\n\nerror: b"),
            expected: 2,
        };
        assert!(refused.none_ran());
    }

    #[test]
    fn a_batch_reply_can_hold_json() {
        let r = split_batch_reply("ok\n\n\n{\n    \"address\": \"0x1\"\n}\n");
        assert_eq!(r.len(), 2);
        assert!(r[1].starts_with('{'));
    }

    #[test]
    fn builds_batch_requests() {
        let ds = [
            Dispatch::SendKeyState {
                mods: "".into(),
                key: "a".into(),
                state: KeyState::Down,
                window: "address:0x42".into(),
            },
            Dispatch::SendKeyState {
                mods: "".into(),
                key: "a".into(),
                state: KeyState::Up,
                window: "address:0x42".into(),
            },
        ];
        assert_eq!(
            batch_request(Provider::Lua, &ds).unwrap(),
            "[[BATCH]]dispatch hl.dsp.send_key_state({ mods = \"\", key = \"a\", state = \"down\", window = \"address:0x42\" }) ; \
             dispatch hl.dsp.send_key_state({ mods = \"\", key = \"a\", state = \"up\", window = \"address:0x42\" })"
        );
        assert_eq!(
            batch_request(Provider::Hyprlang, &ds[..1]).unwrap(),
            "[[BATCH]]dispatch sendkeystate , a, down, address:0x42"
        );
        // A `;` inside an argument can't split the batch.
        let tricky = [Dispatch::Exec {
            cmd: "a ; b".into(),
            rule: None,
        }];
        assert_eq!(
            batch_request(Provider::Lua, &tricky).unwrap(),
            "[[BATCH]]dispatch hl.dsp.exec_cmd(\"a \\059 b\")"
        );
        assert!(batch_request(Provider::Hyprlang, &tricky).is_err());
    }

    /// A fake Hyprland socket answering each connection with the next reply.
    fn fake_socket(name: &str, replies: Vec<&'static str>) -> (PathBuf, std::sync::mpsc::Receiver<String>) {
        // Relative to the crate (tests run there): short enough for a socket
        // path, and inside the workspace's target directory, not /tmp.
        let dir = PathBuf::from(format!("../../target/hypr-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(".socket.sock");
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            for reply in replies {
                let Ok((mut s, _)) = listener.accept() else { return };
                let mut req = String::new();
                s.read_to_string(&mut req).unwrap();
                tx.send(req).unwrap();
                s.write_all(reply.as_bytes()).unwrap();
            }
        });
        (path, rx)
    }

    #[test]
    fn batch_over_a_fake_socket_counts_answers() {
        let (path, reqs) = fake_socket("batch", vec!["ok\n\n\nok\n\n\nerror: gone"]);
        let ds = vec![Dispatch::Focus("address:0x1".into()); 3];
        let out = batch_at(&path, Provider::Lua, &ds).unwrap();
        assert!(out.complete());
        assert_eq!(out.confirmed(), 2);
        assert!(
            reqs.recv()
                .unwrap()
                .starts_with("[[BATCH]]dispatch hl.dsp.focus(")
        );
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn parses_clients_and_drops_unmapped() {
        let json = r#"[
            {"address":"0x1","mapped":true,"hidden":false,"at":[10,20],"size":[300,200],"workspace":{"id":3,"name":"3"},
             "monitor":0,"class":"chromium","title":"Cart | eBay - Chromium","pid":112817,"xwayland":false,
             "focusHistoryID":1,"stableId":"18a2b"},
            {"address":"0x2","mapped":false,"class":"x","title":"y","pid":1}
        ]"#;
        let ws = parse_clients(json);
        assert_eq!(ws.len(), 1);
        let w = &ws[0];
        assert_eq!(
            (w.pid, w.workspace, w.at, w.size),
            (112817, Some(3), Some([10, 20]), Some([300, 200]))
        );
        assert_eq!(w.stable_id.as_deref(), Some("18a2b"));
        assert_eq!(w.selector(), "address:0x1");
    }

    fn test_dir(name: &str) -> PathBuf {
        let dir = PathBuf::from(format!("../../target/hypr-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// hunt-linux-fable #14.
    #[test]
    fn a_title_that_is_not_utf8_hides_no_window() {
        let dir = test_dir("latin1");
        let path = dir.join(".socket.sock");
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            s.read_to_end(&mut Vec::new()).unwrap();
            s.write_all(
                b"[{\"address\":\"0x1\",\"title\":\"caf\xe9\"},{\"address\":\"0x2\",\"title\":\"Notes\"}]",
            )
            .unwrap();
        });
        let ws = parse_clients(&request_at(&path, "j/clients").unwrap());
        assert_eq!(ws.len(), 2);
        assert_eq!(ws[1].title, "Notes");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// hunt-linux-astra #31: a slow trickle must not restart the clock with every read.
    #[test]
    fn a_request_ends_at_its_limit() {
        let dir = test_dir("slow");
        let path = dir.join(".socket.sock");
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            while s.write_all(b" ").is_ok() {
                std::thread::sleep(Duration::from_millis(30));
            }
        });
        let start = Instant::now();
        assert!(request_within(&path, "j/clients", Duration::from_millis(100)).is_err());
        assert!(
            start.elapsed() < Duration::from_secs(10), // the trickle itself never ends
            "{:?}",
            start.elapsed()
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// hunt-linux-astra #18.
    #[test]
    fn no_window_and_no_answer_are_different() {
        assert_eq!(parse_active("{}").unwrap(), None);
        assert!(parse_active("").is_err());
        assert_eq!(
            parse_active(r#"{"address":"0x7"}"#).unwrap().unwrap().address,
            "0x7"
        );
    }

    /// hunt-linux-fable #19.
    #[test]
    fn a_stale_signature_gives_way_to_the_live_instance() {
        let hypr = test_dir("stale");
        let live = hypr.join("live");
        std::fs::create_dir_all(&live).unwrap();
        let _l = std::os::unix::net::UnixListener::bind(live.join(".socket.sock")).unwrap();
        std::fs::write(
            live.join("hyprland.lock"),
            format!("{}\nwayland-1\n", std::process::id()),
        )
        .unwrap();
        assert_eq!(choose_instance(&hypr, Some("deadbeef"), None), Some(live.clone()));
        assert_eq!(choose_instance(&hypr, None, None), Some(live.clone()));
        // Two live seats and no hint which is ours: keep what was named.
        let other = hypr.join("other");
        std::fs::create_dir_all(&other).unwrap();
        let _o = std::os::unix::net::UnixListener::bind(other.join(".socket.sock")).unwrap();
        std::fs::write(
            other.join("hyprland.lock"),
            format!("{}\nwayland-2\n", std::process::id()),
        )
        .unwrap();
        assert_eq!(
            choose_instance(&hypr, Some("deadbeef"), None),
            Some(hypr.join("deadbeef"))
        );
        assert_eq!(
            choose_instance(&hypr, Some("deadbeef"), Some("wayland-2")),
            Some(other.clone())
        );
        assert_eq!(choose_instance(&hypr, Some("other"), None), Some(other));
        let _ = std::fs::remove_dir_all(hypr);
    }

    /// hunt-linux-astra #32.
    #[test]
    fn dropping_the_event_reader_closes_its_socket() {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let (_tx, rx) = channel();
        drop(Events { rx, stream: ours });
        let mut left = Vec::new();
        theirs.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        assert_eq!((&theirs).read_to_end(&mut left).unwrap(), 0);
    }

    fn mon(id: i32, x: i32, y: i32, scale: f64) -> Monitor {
        Monitor { id, x, y, scale }
    }

    #[test]
    fn rebases_global_window_coordinates_to_capture_space() {
        let l = CaptureLayout::from_monitors(&[mon(0, 3747, 1440, 1.8), mon(1, 5667, 0, 2.0)]).unwrap();
        assert_eq!(
            l.map_bounds([4714, 1494], [931, 1124]),
            Some(([1934, 2988], [1862, 2248]))
        );
    }

    #[test]
    fn negative_monitor_origins_and_scale_floor() {
        let l = CaptureLayout::from_monitors(&[mon(0, -1920, 0, 1.0), mon(1, 0, 0, 2.0)]).unwrap();
        assert_eq!(
            l.map_bounds([-1800, 100], [600, 400]),
            Some(([240, 200], [1200, 800]))
        );
        let l = CaptureLayout::from_monitors(&[mon(0, 0, 0, 0.75)]).unwrap();
        assert_eq!(l.map_bounds([0, 0], [100, 100]), Some(([0, 0], [100, 100])));
        let l = CaptureLayout::from_monitors(&[mon(0, 0, 0, 1.25)]).unwrap();
        assert_eq!(l.map_bounds([1, 1], [1, 1]), Some(([1, 1], [2, 2])));
        assert!(CaptureLayout::from_monitors(&[]).is_none());
        assert!(CaptureLayout::from_monitors(&[mon(7, 0, 0, 0.0)]).is_none());
    }

    #[test]
    fn prefers_the_instance_owning_our_wayland_display_then_the_newest() {
        let c = |s: &str, m: bool, t: u64| InstanceCandidate {
            signature: s.into(),
            wayland_display_matches: m,
            modified: SystemTime::UNIX_EPOCH + Duration::from_secs(t),
        };
        assert_eq!(
            select_instance(vec![c("match", true, 0), c("newer", false, 10)])
                .unwrap()
                .signature,
            "match"
        );
        assert_eq!(
            select_instance(vec![c("older", false, 0), c("newer", false, 10)])
                .unwrap()
                .signature,
            "newer"
        );
    }
}
