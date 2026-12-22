//! Open an app by its desktop entry id or name, without a shell.
use anyhow::{Result, bail};
use parachute_config::store::command;
use std::path::PathBuf;
use std::process::Stdio;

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
        .or_else(|| {
            all.iter()
                .find(|(id, _)| id.to_lowercase().ends_with(&format!(".{tl}")))
        })
        .or_else(|| {
            all.iter()
                .find(|(id, n)| id.to_lowercase().contains(&tl) || n.to_lowercase().contains(&tl))
        })
        .map(|(id, _)| id.clone())
}

/// The entry whose id or name is exactly `target` (case ignored), or the key of a user
/// override. Unlike [`find`] nothing is guessed: used before the planner is asked, when a wrong
/// app would be opened with nobody having chosen it.
pub fn find_exact(target: &str) -> Option<String> {
    let t = target.trim();
    if t.is_empty() {
        return None;
    }
    if override_for(t, None).is_some() {
        return Some(t.to_string());
    }
    let all = entries();
    let mut hits = all
        .iter()
        .filter(|(id, n)| id.eq_ignore_ascii_case(t) || n.eq_ignore_ascii_case(t));
    let hit = hits.next()?;
    // Two apps with the same name: the planner sees both and picks.
    hits.next().is_none().then(|| hit.0.clone())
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

/// Set for every app Parachute starts. Qt apps and Chromium (also Electron apps) build their
/// accessibility tree only when the desktop says an assistive tool is running, or these are
/// set; without them their windows read as empty and the agent works blind. GTK ignores them.
const A11Y_ENV: [(&str, &str); 3] = [
    ("QT_LINUX_ACCESSIBILITY_ALWAYS_ON", "1"),
    ("QT_ACCESSIBILITY", "1"),
    ("ACCESSIBILITY_ENABLED", "1"),
];

/// `argv` behind `env VAR=1 ...`, for launches where the compositor, not us, is the parent.
fn with_a11y_env(argv: Vec<String>) -> Vec<String> {
    std::iter::once("env".to_string())
        .chain(A11Y_ENV.iter().map(|(k, v)| format!("{k}={v}")))
        .chain(argv)
        .collect()
}

fn spawn_detached(cmd: &[String]) -> Result<()> {
    // uwsm puts the app in its own systemd scope on Omarchy, as Omarchy's launcher does.
    let (prog, args): (&str, Vec<&str>) = if crate::hypr::detected() && which("uwsm") {
        (
            "uwsm",
            ["app", "--"]
                .into_iter()
                .chain(cmd.iter().map(String::as_str))
                .collect(),
        )
    } else {
        (cmd[0].as_str(), cmd[1..].iter().map(String::as_str).collect())
    };
    command(prog)
        .args(args)
        .envs(A11Y_ENV)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    Ok(())
}

/// One shell word, for a command line the compositor runs through its shell.
fn sh_quote(arg: &str) -> String {
    if !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./=:@%+,".contains(c))
    {
        return arg.to_string();
    }
    format!("'{}'", arg.replace('\'', "'\\''"))
}

/// On Hyprland, launch through the compositor's `exec` (typed, Lua-escaped)
/// instead of spawning ourselves, when that is the better route:
/// - our environment lacks the session's `WAYLAND_DISPLAY` (run from SSH, a
///   systemd unit or another seat), so a child of ours would not reach the
///   desktop, while the compositor's child inherits the session; or
/// - uwsm is missing, so there is no session-aware spawner to use.
///
/// `PARACHUTE_HYPR_EXEC=1` forces it. With uwsm and a desktop environment
/// (Omarchy's normal case) uwsm stays the default: it gives the app its own
/// systemd scope, as Omarchy's own launcher does.
fn use_hypr_exec() -> bool {
    if !crate::hypr::detected() {
        return false;
    }
    if std::env::var("PARACHUTE_HYPR_EXEC").is_ok_and(|v| v == "1") {
        return true;
    }
    std::env::var_os("WAYLAND_DISPLAY").is_none() || !which("uwsm")
}

fn hypr_exec(argv: &[String]) -> Result<()> {
    let cmd = argv.iter().map(|a| sh_quote(a)).collect::<Vec<_>>().join(" ");
    crate::hypr::dispatch(&crate::hypr_lua::Dispatch::Exec { cmd, rule: None })
}

/// The command the compositor should run for a desktop entry id.
fn entry_command(id: &str) -> Vec<String> {
    if which("uwsm") {
        vec!["uwsm".into(), "app".into(), "--".into(), format!("{id}.desktop")]
    } else if which("gtk-launch") {
        vec!["gtk-launch".into(), id.into()]
    } else {
        vec![
            "gio".into(),
            "launch".into(),
            desktop_path(id).unwrap_or_else(|| format!("{id}.desktop")),
        ]
    }
}

fn desktop_path(id: &str) -> Option<String> {
    dirs()
        .into_iter()
        .map(|d| d.join(format!("{id}.desktop")))
        .find(|p| p.is_file())
        .map(|p| p.to_string_lossy().into_owned())
}

fn which(prog: &str) -> bool {
    std::env::var("PATH")
        .unwrap_or_default()
        .split(':')
        .any(|d| std::path::Path::new(d).join(prog).is_file())
}

pub fn open(target: &str) -> Result<String> {
    let id = find(target);
    let exec = use_hypr_exec();
    if let Some(cmd) = override_for(target, id.as_deref()) {
        if exec {
            let mut argv = cmd.clone();
            if which("uwsm") {
                argv = ["uwsm", "app", "--"]
                    .into_iter()
                    .map(String::from)
                    .chain(argv)
                    .collect();
            }
            hypr_exec(&with_a11y_env(argv))?;
            return Ok(format!("{} (launch.json, hyprland exec)", cmd[0]));
        }
        spawn_detached(&cmd)?;
        return Ok(format!("{} (launch.json)", cmd[0]));
    }
    let Some(id) = id else {
        bail!("no installed app matches {target:?}");
    };
    if exec {
        hypr_exec(&with_a11y_env(entry_command(&id)))?;
        return Ok(format!("{id} (hyprland exec)"));
    }
    if crate::hypr::detected() && which("uwsm") {
        spawn_detached(&[format!("{id}.desktop")])?;
        return Ok(id);
    }
    let status = command("gtk-launch")
        .arg(&id)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    match status {
        Ok(s) if s.success() => Ok(id),
        _ => {
            // gtk-launch missing or failed: try gio.
            let ok = command("gio")
                .args(["launch", &format!("{id}.desktop")])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if ok {
                Ok(id)
            } else {
                bail!("could not launch {id}")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_shell_words() {
        assert_eq!(
            sh_quote("org.gnome.TextEditor.desktop"),
            "org.gnome.TextEditor.desktop"
        );
        assert_eq!(sh_quote("--user-data-dir=/x"), "--user-data-dir=/x");
        assert_eq!(sh_quote("a b"), "'a b'");
        assert_eq!(sh_quote("it's"), "'it'\\''s'");
        assert_eq!(sh_quote("$(rm -rf ~)"), "'$(rm -rf ~)'");
        assert_eq!(sh_quote(""), "''");
    }
}
