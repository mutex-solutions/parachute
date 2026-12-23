//! Open an app by its desktop entry id or name, without a shell.
use crate::child::command;
use anyhow::{Result, bail};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::mpsc::{Receiver, channel};

/// The folders with desktop entries, the user's first: an entry there replaces one with the
/// same id further down.
fn dirs() -> Vec<PathBuf> {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
    let mut v = Vec::new();
    if let Some(own) = var("XDG_DATA_HOME").map(PathBuf::from) {
        v.push(own.join("applications"));
    } else if let Some(home) = var("HOME") {
        v.push(PathBuf::from(home).join(".local/share/applications"));
    }
    let data = var("XDG_DATA_DIRS").unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    v.extend(
        std::env::split_paths(&data)
            .filter(|d| !d.as_os_str().is_empty())
            .map(|d| d.join("applications")),
    );
    v.push("/var/lib/flatpak/exports/share/applications".into());
    v.push("/var/lib/snapd/desktop/applications".into());
    v
}

/// One installed app.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Entry {
    /// The desktop file id without `.desktop`; a subfolder is part of it (`kde/x` is `kde-x`).
    pub id: String,
    /// `Name=`.
    pub name: String,
    /// `Name[xx]=` in the user's language, when there is one.
    pub local_name: Option<String>,
    pub path: PathBuf,
    /// `StartupWMClass=` and the program `Exec=` runs, to know the app's window by.
    wm_class: Option<String>,
    program: Option<String>,
}

impl Entry {
    fn names(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.name.as_str()).chain(self.local_name.as_deref())
    }
}

/// Languages to look for in `Name[xx]=`, best first: `fr_FR.UTF-8` gives `fr_FR`, `fr`.
fn languages() -> Vec<String> {
    let var = |n: &str| std::env::var(n).ok().filter(|v| !v.is_empty());
    let locale = var("LC_ALL")
        .or_else(|| var("LC_MESSAGES"))
        .or_else(|| var("LANG"));
    let locale = locale.unwrap_or_default();
    if locale.is_empty() || locale == "C" || locale.starts_with("C.") || locale == "POSIX" {
        return Vec::new();
    }
    let wanted = var("LANGUAGE").unwrap_or(locale);
    let mut out = Vec::new();
    for l in wanted.split(':') {
        let l = l.split(['.', '@']).next().unwrap_or("");
        for l in [l, l.split('_').next().unwrap_or("")] {
            if !l.is_empty() && !out.iter().any(|o| o == l) {
                out.push(l.to_string());
            }
        }
    }
    out
}

/// Reads one desktop file. `None` if it is hidden or its program is not installed.
fn parse_entry(id: String, path: PathBuf, text: &str, languages: &[String]) -> Option<Entry> {
    let mut keys = std::collections::HashMap::new();
    let group = text
        .lines()
        .map(str::trim)
        .skip_while(|l| *l != "[Desktop Entry]")
        .skip(1)
        .take_while(|l| !l.starts_with('['));
    for (key, value) in group.filter_map(|l| l.split_once('=')) {
        keys.entry(key.trim()).or_insert(value.trim());
    }
    let is_true = |k: &str| keys.get(k) == Some(&"true");
    if is_true("NoDisplay") || is_true("Hidden") {
        return None;
    }
    if keys.get("TryExec").is_some_and(|p| !p.is_empty() && !which(p)) {
        return None;
    }
    let local = languages
        .iter()
        .find_map(|l| keys.get(format!("Name[{l}]").as_str()));
    let program = keys.get("Exec").and_then(|e| {
        let word = e.split_whitespace().find(|w| *w != "env" && !w.contains('='))?;
        Some(word.trim_matches('"').rsplit('/').next()?.to_string())
    });
    Some(Entry {
        name: keys.get("Name").map_or_else(|| id.clone(), |n| n.to_string()),
        local_name: local.map(|n| n.to_string()),
        wm_class: keys.get("StartupWMClass").map(|c| c.to_string()),
        program,
        id,
        path,
    })
}

/// Every desktop file below `dir` with its id.
fn desktop_files(dir: &Path, prefix: &str, depth: u8, out: &mut Vec<(String, PathBuf)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let path = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if let Some(id) = name.strip_suffix(".desktop") {
            out.push((format!("{prefix}{id}"), path));
        } else if depth > 0 && path.is_dir() {
            desktop_files(&path, &format!("{prefix}{name}-"), depth - 1, out);
        }
    }
}

fn read_entries(dirs: &[PathBuf], languages: &[String]) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for dir in dirs {
        let mut files = Vec::new();
        desktop_files(dir, "", 4, &mut files);
        files.sort();
        for (id, path) in files {
            // Also an entry that hides the app takes the id, so nothing further down shows it.
            if !seen.insert(id.clone()) {
                continue;
            }
            let Ok(text) = std::fs::read(&path) else { continue };
            out.extend(parse_entry(id, path, &String::from_utf8_lossy(&text), languages));
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// The installed apps, by id.
pub fn installed() -> Vec<Entry> {
    read_entries(&dirs(), &languages())
}

/// Desktop entries: (id without .desktop, Name=).
pub fn entries() -> Vec<(String, String)> {
    installed().into_iter().map(|e| (e.id, e.name)).collect()
}

/// What the program asks to open, without the `app:` the planner may put in front.
fn wanted(target: &str) -> &str {
    let t = target.trim();
    t.strip_prefix("app:").unwrap_or(t).trim()
}

/// Case ignored, in every script ("Éditeur" is "éditeur").
fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// Exact names first; only then a part of one.
fn find_in<'a>(all: &'a [Entry], target: &str) -> Option<&'a Entry> {
    let t = wanted(target);
    if t.is_empty() {
        return None;
    }
    let tl = t.to_lowercase();
    let last_part = format!(".{tl}");
    all.iter()
        .find(|e| same(&e.id, t))
        .or_else(|| all.iter().find(|e| e.names().any(|n| same(n, t))))
        .or_else(|| all.iter().find(|e| e.id.to_lowercase().ends_with(&last_part)))
        .or_else(|| {
            all.iter().find(|e| {
                e.id.to_lowercase().contains(&tl) || e.names().any(|n| n.to_lowercase().contains(&tl))
            })
        })
}

/// Find the entry for `target` ("app:gnome-text-editor", "Text Editor", "org.gnome.TextEditor").
pub fn find(target: &str) -> Option<String> {
    find_in(&installed(), target).map(|e| e.id.clone())
}

/// The entry whose id or name is exactly `target` (case ignored), or the key of a user
/// override. Unlike [`find`] nothing is guessed: used before the planner is asked, when a wrong
/// app would be opened with nobody having chosen it.
pub fn find_exact(target: &str) -> Option<String> {
    let t = target.trim();
    if t.is_empty() {
        return None;
    }
    if override_for(&[t]).is_some() {
        return Some(t.to_string());
    }
    let all = installed();
    let mut hits = all
        .iter()
        .filter(|e| same(&e.id, t) || e.names().any(|n| same(n, t)));
    let hit = hits.next()?;
    // Two apps with the same name: the planner sees both and picks.
    hits.next().is_none().then(|| hit.id.clone())
}

/// User overrides: `~/.config/parachute/launch.json`, `{"chromium": ["chromium", "--user-data-dir=..."]}`.
/// Keys match a desktop id or app name, case ignored.
///
/// `names` are the ways to name the app, the most direct first; the first with an override wins.
fn override_for(names: &[&str]) -> Option<Vec<String>> {
    let home = std::env::var("HOME").ok()?;
    let text = std::fs::read_to_string(format!("{home}/.config/parachute/launch.json")).ok()?;
    let map: std::collections::BTreeMap<String, Vec<String>> = serde_json::from_str(&text).ok()?;
    pick_override(&map, names)
}

fn pick_override(
    map: &std::collections::BTreeMap<String, Vec<String>>,
    names: &[&str],
) -> Option<Vec<String>> {
    names
        .iter()
        .find_map(|n| map.iter().find(|(k, v)| same(k, n) && !v.is_empty()))
        .map(|(_, v)| v.clone())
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

fn spawn_detached(cmd: &[String]) -> Result<Receiver<bool>> {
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
    let child = command(prog)
        .args(args)
        .envs(A11Y_ENV)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    Ok(watch(child))
}

/// Waits for `child` in the background, so that it does not stay behind as a zombie, and tells
/// whether it ended well.
fn watch(mut child: std::process::Child) -> Receiver<bool> {
    let (tx, rx) = channel();
    let _ = std::thread::Builder::new()
        .name("launched".into())
        .spawn(move || {
            let ended_well = child.wait().is_ok_and(|s| s.success());
            let _ = tx.send(ended_well);
        });
    rx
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
fn entry_command(entry: &Entry) -> Vec<String> {
    if which("uwsm") {
        vec!["uwsm".into(), "app".into(), "--".into(), uwsm_name(entry)]
    } else if which("gtk-launch") {
        vec!["gtk-launch".into(), entry.id.clone()]
    } else {
        vec!["gio".into(), "launch".into(), path_of(entry)]
    }
}

fn path_of(entry: &Entry) -> String {
    entry.path.to_string_lossy().into_owned()
}

/// uwsm takes an entry by its id, but refuses ids with spaces or other unusual characters
/// ("Game Vibes.desktop", common for web apps); those it takes by path.
fn uwsm_name(entry: &Entry) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "_.-".contains(c);
    if entry.id.chars().all(plain) && !entry.id.starts_with(['.', '-']) {
        format!("{}.desktop", entry.id)
    } else {
        path_of(entry)
    }
}

fn which(prog: &str) -> bool {
    if prog.contains('/') {
        return Path::new(prog).is_file();
    }
    std::env::var("PATH")
        .unwrap_or_default()
        .split(':')
        .any(|d| Path::new(d).join(prog).is_file())
}

/// A started app: what to log, and how to know its window.
pub struct Launched {
    pub note: String,
    /// The app as the task names it.
    pub name: String,
    /// Names its window's class or title may carry, lower case.
    pub known_as: Vec<String>,
    /// How the launcher ended (true = well), once it has; `None` when it is not our child.
    pub ended: Option<Receiver<bool>>,
}

impl Launched {
    /// Whether a window of this class and title can be the launched app's. A guess by name:
    /// used only for windows that were already open, never to turn down a new one.
    pub fn owns(&self, class: &str, title: &str) -> bool {
        let (class, title) = (class.to_lowercase(), title.to_lowercase());
        let last = class.rsplit('.').next().unwrap_or("");
        self.known_as.iter().any(|n| {
            class == *n
                || (last.len() > 2 && last == n.rsplit('.').next().unwrap_or(""))
                || (n.len() > 2 && (class.contains(n.as_str()) || title.contains(n.as_str())))
        })
    }
}

/// Launchers that start something else: their name says nothing about the window.
fn is_wrapper(program: &str) -> bool {
    [
        "env",
        "sh",
        "bash",
        "flatpak",
        "snap",
        "uwsm",
        "gtk-launch",
        "gio",
        "xdg-open",
        "python3",
    ]
    .contains(&program)
        || program.starts_with("omarchy-")
}

pub fn open(target: &str) -> Result<Launched> {
    let all = installed();
    let t = wanted(target);
    if t.is_empty() {
        bail!("no app is named: {target:?}");
    }
    let entry = find_in(&all, t);
    let mut names = vec![t];
    if let Some(e) = entry {
        names.push(&e.id);
        names.extend(e.names());
    }
    let mut known_as: Vec<String> = names.iter().map(|n| n.to_lowercase()).collect();
    let mut programs: Vec<&str> = Vec::new();
    if let Some(e) = entry {
        known_as.extend(e.wm_class.iter().map(|c| c.to_lowercase()));
        programs.extend(e.program.as_deref());
    }
    let own = override_for(&names);
    if let Some(cmd) = &own {
        programs.extend(cmd[0].rsplit('/').next());
    }
    let programs = programs.into_iter().filter(|p| !is_wrapper(p));
    known_as.extend(programs.map(str::to_lowercase));
    known_as.retain(|n| !n.is_empty());
    let launched = |note: String, ended| {
        Ok(Launched {
            note,
            name: t.to_string(),
            known_as: known_as.clone(),
            ended,
        })
    };
    let exec = use_hypr_exec();
    if let Some(cmd) = own {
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
            return launched(format!("{} (launch.json, hyprland exec)", cmd[0]), None);
        }
        let ended = spawn_detached(&cmd)?;
        return launched(format!("{} (launch.json)", cmd[0]), Some(ended));
    }
    let Some(entry) = entry else {
        bail!("no installed app matches {target:?}");
    };
    let id = entry.id.clone();
    if exec {
        hypr_exec(&with_a11y_env(entry_command(entry)))?;
        return launched(format!("{id} (hyprland exec)"), None);
    }
    if crate::hypr::detected() && which("uwsm") {
        let ended = spawn_detached(&[uwsm_name(entry)])?;
        return launched(id, Some(ended));
    }
    let ran = |prog: &str, args: &[&str]| {
        command(prog)
            .args(args)
            .envs(A11Y_ENV)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    };
    // gio, when gtk-launch is missing or failed, takes a file, not an id.
    if ran("gtk-launch", &[&id]) || ran("gio", &["launch", &path_of(entry)]) {
        return launched(id, None);
    }
    bail!("could not launch {id}")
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

    /// A folder of desktop files, removed when dropped.
    struct Apps(PathBuf);
    impl Apps {
        fn new(name: &str, files: &[(&str, &str)]) -> Self {
            let dir = PathBuf::from(format!("../../target/apps-test-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            for (path, text) in files {
                let path = dir.join(path);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, format!("[Desktop Entry]\n{text}\n")).unwrap();
            }
            Self(dir)
        }
        fn read(&self, languages: &[&str]) -> Vec<Entry> {
            let languages: Vec<String> = languages.iter().map(|l| l.to_string()).collect();
            read_entries(&[self.0.join("user"), self.0.join("system")], &languages)
        }
    }
    impl Drop for Apps {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn found(all: &[Entry], target: &str) -> Option<String> {
        find_in(all, target).map(|e| e.id.clone())
    }

    /// hunt-linux-astra #38.
    #[test]
    fn a_blank_target_opens_nothing() {
        let apps = Apps::new("blank", &[("user/calc.desktop", "Name=Calculator")]);
        for blank in ["app:", "", "  ", "app:  "] {
            assert_eq!(found(&apps.read(&[]), blank), None, "{blank:?}");
            assert!(open(blank).is_err(), "{blank:?}");
        }
        assert_eq!(found(&apps.read(&[]), "app:Calc"), Some("calc".into()));
    }

    /// hunt-linux-astra #42, #43, #44; hunt-linux-fable #21.
    #[test]
    fn the_users_entry_replaces_the_systems() {
        let apps = Apps::new(
            "order",
            &[
                ("user/same.desktop", "Name=Zulu Preferred"),
                ("system/same.desktop", "Name=Alpha Lower"),
                ("user/tool.desktop", "Name=Tool\nNoDisplay=true"),
                ("system/tool.desktop", "Name=Hidden Tool"),
                ("system/gone.desktop", "Name=Gone App\nHidden=true"),
                ("system/try.desktop", "Name=Missing Program\nTryExec=/nowhere/x"),
                ("system/kde/child.desktop", "Name=Nested"),
                (
                    "system/act.desktop",
                    "Name=Shown\n[Desktop Action x]\nNoDisplay=true",
                ),
            ],
        );
        let all = apps.read(&[]);
        let ids: Vec<&str> = all.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["act", "kde-child", "same"]);
        assert_eq!(found(&all, "Zulu Preferred"), Some("same".into()));
        assert_eq!(found(&all, "Alpha Lower"), None);
        assert!(all[2].path.ends_with("user/same.desktop"));
    }

    /// cross-linux-astra new #3 and #9.
    #[test]
    fn names_match_in_any_script_and_in_the_users_language() {
        let apps = Apps::new(
            "names",
            &[
                ("user/AlphaPaint.desktop", "Name=Éditeur de dessins"),
                ("user/ZenPaint.desktop", "Name=Éditeur"),
                ("user/ex.desktop", "Name=Example\nName[fr]=Exemple français"),
            ],
        );
        let all = apps.read(&["fr_FR", "fr"]);
        assert_eq!(found(&all, "Éditeur"), Some("ZenPaint".into()));
        assert_eq!(found(&all, "éditeur"), Some("ZenPaint".into()));
        assert_eq!(found(&all, "exemple français"), Some("ex".into()));
        assert_eq!(found(&all, "Example"), Some("ex".into()));
        assert_eq!(found(&apps.read(&[]), "Exemple français"), None);
    }

    /// hunt-linux-astra #41.
    #[test]
    fn an_override_is_found_by_every_name_of_the_app() {
        let map = std::collections::BTreeMap::from([
            ("Office Writer".to_string(), vec!["mine".to_string()]),
            ("org.office.Editor".to_string(), vec!["by-id".to_string()]),
        ]);
        let pick = |names: &[&str]| pick_override(&map, names).map(|v| v[0].clone());
        assert_eq!(pick(&["writer", "x", "office writer"]), Some("mine".into()));
        // The name that was asked for goes before the others.
        assert_eq!(
            pick(&["org.office.Editor", "Office Writer"]),
            Some("by-id".into())
        );
        assert_eq!(pick(&["Calc"]), None);
    }

    /// hunt-linux-fable #7, #22; hunt-linux-astra #39.
    #[test]
    fn unusual_ids_go_to_uwsm_by_path() {
        let entry = |id: &str| Entry {
            id: id.into(),
            path: format!("/apps/{id}.desktop").into(),
            ..Entry::default()
        };
        assert_eq!(
            uwsm_name(&entry("org.gnome.Calculator")),
            "org.gnome.Calculator.desktop"
        );
        assert_eq!(uwsm_name(&entry("Game Vibes")), "/apps/Game Vibes.desktop");
        assert_eq!(path_of(&entry("a")), "/apps/a.desktop");
    }

    /// hunt-linux-fable #23, hunt-linux-astra #45.
    #[test]
    fn a_launched_program_is_waited_for() {
        let start = |prog: &str| {
            let child = command(prog).spawn().unwrap();
            let pid = child.id();
            let ended_well = watch(child)
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap();
            // Reaped: no entry left, not even as a zombie.
            (ended_well, Path::new(&format!("/proc/{pid}")).exists())
        };
        assert_eq!(start("true"), (true, false));
        assert_eq!(start("false"), (false, false));
    }

    #[test]
    fn a_window_is_known_by_the_apps_names() {
        let l = Launched {
            note: String::new(),
            name: "Calculator".into(),
            known_as: vec!["org.gnome.calculator".into(), "calculator".into()],
            ended: None,
        };
        assert!(l.owns("org.gnome.Calculator", "Calculator"));
        assert!(l.owns("gnome-calculator", ""));
        assert!(!l.owns("org.gnome.Calendar", "Calendar"));
        assert!(!l.owns("", "Private chat"));
    }
}
