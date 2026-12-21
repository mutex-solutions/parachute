//! A minimal Hyprland IPC client over its UNIX socket (not hyprland-rs, which is GPL).
//! Only an allowlist of dispatchers can be sent.
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

pub fn socket() -> Option<PathBuf> {
    let sig = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
    let rt = std::env::var("XDG_RUNTIME_DIR").ok()?;
    let p = PathBuf::from(rt).join("hypr").join(sig).join(".socket.sock");
    p.exists().then_some(p)
}

pub fn detected() -> bool {
    socket().is_some()
}

fn request(cmd: &str) -> Result<String> {
    let path = socket().context("not a Hyprland session")?;
    let mut s = UnixStream::connect(&path)?;
    s.set_read_timeout(Some(Duration::from_millis(800)))?;
    s.write_all(cmd.as_bytes())?;
    let mut out = String::new();
    s.read_to_string(&mut out)?;
    Ok(out)
}

pub fn query(what: &str) -> Result<Value> {
    Ok(serde_json::from_str(&request(&format!("j/{what}"))?)?)
}

#[derive(Debug, Clone)]
pub struct Window {
    pub address: String,
    pub class: String,
    pub title: String,
    pub pid: u32,
}

fn window(v: &Value) -> Option<Window> {
    let address = v["address"].as_str()?.to_string();
    if address == "0x0" || v["mapped"] == false || v["hidden"] == true {
        return None;
    }
    Some(Window {
        address,
        class: v["class"].as_str().unwrap_or("").to_string(),
        title: v["title"].as_str().unwrap_or("").to_string(),
        pid: v["pid"].as_u64().unwrap_or(0) as u32,
    })
}

pub fn active_window() -> Option<Window> {
    window(&query("activewindow").ok()?)
}

pub fn clients() -> Vec<Window> {
    query("clients")
        .ok()
        .and_then(|v| v.as_array().map(|a| a.iter().filter_map(window).collect()))
        .unwrap_or_default()
}

const ALLOWED: &[&str] = &["focuswindow", "sendshortcut", "exec", "workspace", "closewindow"];

pub fn dispatch(dispatcher: &str, arg: &str) -> Result<()> {
    if !ALLOWED.contains(&dispatcher) {
        bail!("dispatcher {dispatcher} not allowed");
    }
    let out = request(&format!("/dispatch {dispatcher} {arg}"))?;
    if out.trim() != "ok" {
        bail!("hyprland: {}", out.trim());
    }
    Ok(())
}
