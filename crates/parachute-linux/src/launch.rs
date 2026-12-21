//! Open an app by its desktop entry id or name, without a shell.
use anyhow::{Result, bail};
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        v.push(PathBuf::from(home).join(".local/share/applications"));
    }
    let data = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    for d in data.split(':').filter(|d| !d.is_empty()) {
        v.push(PathBuf::from(d).join("applications"));
    }
    v.push("/var/lib/flatpak/exports/share/applications".into());
    v.push("/var/lib/snapd/desktop/applications".into());
    v
}

/// Desktop entries: (id without .desktop, Name=).
pub fn entries() -> Vec<(String, String)> {
    let mut out = Vec::new();
    for d in dirs() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().is_none_or(|x| x != "desktop") {
                continue;
            }
            let id = p.file_stem().unwrap().to_string_lossy().to_string();
            let text = std::fs::read_to_string(&p).unwrap_or_default();
            if text.lines().any(|l| l.trim() == "NoDisplay=true") {
                continue;
            }
            let name = text
                .lines()
                .find_map(|l| l.strip_prefix("Name="))
                .unwrap_or(&id)
                .to_string();
            out.push((id, name));
        }
    }
    out.sort();
    out.dedup_by(|a, b| a.0 == b.0);
    out
}

/// Find the entry for `target` ("app:gnome-text-editor", "Text Editor", "org.gnome.TextEditor").
pub fn find(target: &str) -> Option<String> {
    let t = target.strip_prefix("app:").unwrap_or(target).trim();
    let tl = t.to_lowercase();
    let all = entries();
    all.iter()
        .find(|(id, _)| id.eq_ignore_ascii_case(t))
        .or_else(|| all.iter().find(|(_, n)| n.eq_ignore_ascii_case(t)))
        .or_else(|| all.iter().find(|(id, _)| id.to_lowercase().ends_with(&format!(".{tl}"))))
        .or_else(|| all.iter().find(|(id, n)| id.to_lowercase().contains(&tl) || n.to_lowercase().contains(&tl)))
        .map(|(id, _)| id.clone())
}

/// User overrides: `~/.config/parachute/launch.json`, `{"chromium": ["chromium", "--user-data-dir=..."]}`.
/// Keys match a desktop id or app name, case ignored.
fn override_for(target: &str, id: Option<&str>) -> Option<Vec<String>> {
    let home = std::env::var("HOME").ok()?;
    let text = std::fs::read_to_string(format!("{home}/.config/parachute/launch.json")).ok()?;
    let map: std::collections::BTreeMap<String, Vec<String>> = serde_json::from_str(&text).ok()?;
    map.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(target) || id.is_some_and(|i| k.eq_ignore_ascii_case(i)))
        .map(|(_, v)| v.clone())
        .filter(|v| !v.is_empty())
}

fn spawn_detached(cmd: &[String]) -> Result<()> {
    // uwsm puts the app in its own systemd scope on Omarchy, as Omarchy's launcher does.
    let (prog, args): (&str, Vec<&str>) = if crate::hypr::detected() && which("uwsm") {
        ("uwsm", ["app", "--"].into_iter().chain(cmd.iter().map(String::as_str)).collect())
    } else {
        (cmd[0].as_str(), cmd[1..].iter().map(String::as_str).collect())
    };
    Command::new(prog).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    Ok(())
}

fn which(prog: &str) -> bool {
    std::env::var("PATH").unwrap_or_default().split(':').any(|d| std::path::Path::new(d).join(prog).is_file())
}

pub fn open(target: &str) -> Result<String> {
    let id = find(target);
    if let Some(cmd) = override_for(target, id.as_deref()) {
        spawn_detached(&cmd)?;
        return Ok(format!("{} (launch.json)", cmd[0]));
    }
    let Some(id) = id else {
        bail!("no installed app matches {target:?}");
    };
    if crate::hypr::detected() && which("uwsm") {
        spawn_detached(&[format!("{id}.desktop")])?;
        return Ok(id);
    }
    let status = Command::new("gtk-launch")
        .arg(&id)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    match status {
        Ok(s) if s.success() => Ok(id),
        _ => {
            // gtk-launch missing or failed: try gio.
            let ok = Command::new("gio")
                .args(["launch", &format!("{id}.desktop")])
                .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if ok { Ok(id) } else { bail!("could not launch {id}") }
        }
    }
}
