// SPDX-License-Identifier: MIT
// Adapted from agent-sh/computer-use-linux 7767c18, src/terminal.rs,
// Copyright (c) 2026 Avi Fenesh. Changes: works on hypr::Window, reads the
// details only of terminal descendants, and renders a one-line summary.
// See NOTICE at the repository root.
//
// Not to be confused with terminal.rs, Parachute's own tmux agent terminal.

//! Terminal context from /proc: for a terminal window, its tty, the
//! foreground process and its cwd. Terminals expose no accessibility tree,
//! so this is what the model gets to "manage a terminal".
use crate::hypr::Window;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalWindowContext {
    pub tty: String,
    pub root_process: TerminalProcess,
    pub active_process: Option<TerminalProcess>,
    pub process_count: usize,
    pub confidence: &'static str,
    pub match_reason: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalProcess {
    pub pid: u32,
    pub command_name: String,
    pub command_line: String,
    pub cwd: Option<String>,
}

#[derive(Debug, Clone)]
struct ProcessInfo {
    pid: u32,
    ppid: u32,
    start_ticks: u64,
    command_name: String,
    command_line: String,
    cwd: Option<String>,
    tty_paths: Vec<String>,
}

fn window_id(w: &Window) -> u64 {
    u64::from_str_radix(w.address.trim_start_matches("0x"), 16).unwrap_or(0)
}

/// Terminal context for each window (by address), for the terminal windows
/// among `windows`. Windows of one terminal process are matched to its PTY
/// sessions by creation order, and only when the counts agree.
pub fn terminal_contexts(windows: &[Window]) -> HashMap<String, TerminalWindowContext> {
    let terminal_pids: HashSet<u32> = windows
        .iter()
        .filter(|w| looks_like_terminal_window(w) && w.pid != 0)
        .map(|w| w.pid)
        .collect();
    if terminal_pids.is_empty() {
        return HashMap::new();
    }
    let processes = read_process_table(&terminal_pids);
    contexts_with_processes(windows, &processes)
}

/// The context of one window, matched against every client of the session.
pub fn context_for(window: &Window, all: &[Window]) -> Option<TerminalWindowContext> {
    if !looks_like_terminal_window(window) {
        return None;
    }
    let same: Vec<Window> = all.iter().filter(|w| w.pid == window.pid).cloned().collect();
    let same = if same.iter().any(|w| w.address == window.address) {
        same
    } else {
        vec![window.clone()]
    };
    terminal_contexts(&same).remove(&window.address)
}

fn contexts_with_processes(
    windows: &[Window],
    processes: &[ProcessInfo],
) -> HashMap<String, TerminalWindowContext> {
    let mut out = HashMap::new();
    let mut windows_by_terminal_pid: BTreeMap<u32, Vec<&Window>> = BTreeMap::new();
    for w in windows {
        if looks_like_terminal_window(w) && w.pid != 0 {
            windows_by_terminal_pid.entry(w.pid).or_default().push(w);
        }
    }
    let by_pid: HashMap<u32, &ProcessInfo> = processes.iter().map(|p| (p.pid, p)).collect();
    for (terminal_pid, mut wins) in windows_by_terminal_pid {
        let mut sessions = terminal_sessions_for_pid(terminal_pid, processes, &by_pid);
        if sessions.is_empty() {
            continue;
        }
        wins.sort_by_key(|w| window_id(w));
        sessions.sort_by_key(|s| s.root_start_ticks);
        let (confidence, reason) = if wins.len() == 1 && sessions.len() == 1 {
            (
                "high",
                "Only one terminal window and one PTY session share the terminal app PID.",
            )
        } else if wins.len() == sessions.len() {
            (
                "heuristic",
                "Matched terminal windows to PTY sessions by shared terminal app PID and creation order.",
            )
        } else {
            continue;
        };
        for (w, s) in wins.into_iter().zip(sessions) {
            out.insert(
                w.address.clone(),
                TerminalWindowContext {
                    tty: s.tty,
                    root_process: process_summary(&s.root_process),
                    active_process: s.active_process.as_ref().map(process_summary),
                    process_count: s.process_count,
                    confidence,
                    match_reason: reason,
                },
            );
        }
    }
    out
}

#[derive(Debug, Clone)]
struct TerminalSession {
    tty: String,
    root_process: ProcessInfo,
    active_process: Option<ProcessInfo>,
    process_count: usize,
    root_start_ticks: u64,
}

fn terminal_sessions_for_pid(
    terminal_pid: u32,
    processes: &[ProcessInfo],
    by_pid: &HashMap<u32, &ProcessInfo>,
) -> Vec<TerminalSession> {
    let mut grouped: BTreeMap<String, Vec<ProcessInfo>> = BTreeMap::new();
    for process in processes {
        if process.pid == terminal_pid || !is_descendant_of(process.pid, terminal_pid, by_pid) {
            continue;
        }
        for tty in &process.tty_paths {
            grouped.entry(tty.clone()).or_default().push(process.clone());
        }
    }
    grouped
        .into_iter()
        .filter_map(|(tty, mut processes)| {
            processes.sort_by_key(|p| (process_depth(p.pid, terminal_pid, by_pid), p.start_ticks, p.pid));
            let root_process = processes.first()?.clone();
            let active_process = active_terminal_process(&processes);
            Some(TerminalSession {
                tty,
                root_start_ticks: root_process.start_ticks,
                process_count: processes.len(),
                root_process,
                active_process,
            })
        })
        .collect()
}

/// The newest process on the tty that has no child on it: the foreground job.
fn active_terminal_process(processes: &[ProcessInfo]) -> Option<ProcessInfo> {
    let parents: HashSet<u32> = processes.iter().map(|p| p.ppid).collect();
    processes
        .iter()
        .filter(|p| !parents.contains(&p.pid))
        .max_by_key(|p| (p.start_ticks, p.pid))
        .cloned()
        .or_else(|| processes.iter().max_by_key(|p| (p.start_ticks, p.pid)).cloned())
}

fn process_summary(p: &ProcessInfo) -> TerminalProcess {
    TerminalProcess {
        pid: p.pid,
        command_name: p.command_name.clone(),
        command_line: p.command_line.clone(),
        cwd: p.cwd.clone(),
    }
}

fn is_descendant_of(pid: u32, ancestor: u32, by_pid: &HashMap<u32, &ProcessInfo>) -> bool {
    process_depth(pid, ancestor, by_pid) != usize::MAX
}

fn process_depth(pid: u32, ancestor: u32, by_pid: &HashMap<u32, &ProcessInfo>) -> usize {
    let mut current = pid;
    for depth in 0..128 {
        let Some(p) = by_pid.get(&current) else {
            return usize::MAX;
        };
        if p.ppid == ancestor {
            return depth;
        }
        if p.ppid == 0 || p.ppid == current {
            return usize::MAX;
        }
        current = p.ppid;
    }
    usize::MAX
}

/// Whether the window belongs to a terminal emulator, for the policy. The class alone does not
/// say: `foot --app-id=anything` is still a terminal, so the process behind the window counts
/// too. The title does not count, because a web page can choose it.
pub fn is_terminal(w: &Window) -> bool {
    use parachute_core::agent::risk::is_terminal_app;
    is_terminal_app(&w.class)
        || w.pid != 0
            && fs::read_to_string(format!("/proc/{}/comm", w.pid)).is_ok_and(|name| is_terminal_app(&name))
}

pub fn looks_like_terminal_window(w: &Window) -> bool {
    let class = w.class.trim().to_ascii_lowercase();
    let class = class.strip_suffix(".desktop").unwrap_or(&class);
    TERMINAL_IDENTITIES.contains(&class)
        || terminal_detection_hint_matches(class)
        || terminal_detection_hint_matches(&w.title)
}

fn terminal_detection_hint_matches(value: &str) -> bool {
    let value = value.to_ascii_lowercase();
    TERMINAL_DETECTION_HINTS
        .iter()
        .any(|needle| value.contains(needle))
}

const TERMINAL_IDENTITIES: &[&str] = &[
    "alacritty",
    "com.gexperts.tilix",
    "com.mitchellh.ghostty",
    "com.system76.cosmicterm",
    "foot",
    "footclient",
    "ghostty",
    "gnome-terminal",
    "gnome-terminal-server",
    "io.elementary.terminal",
    "kitty",
    "kgx",
    "konsole",
    "lxterminal",
    "mate-terminal",
    "org.codeberg.dnkl.foot",
    "org.gnome.console",
    "org.gnome.ptyxis",
    "org.gnome.terminal",
    "org.kde.konsole",
    "org.kde.yakuake",
    "org.lxqt.qterminal",
    "org.wezfurlong.wezterm",
    "ptyxis",
    "qterminal",
    "sakura",
    "terminator",
    "tilix",
    "wezterm",
    "wezterm-gui",
    "xfce4-terminal",
    "yakuake",
    "koi8rxterm",
    "rxvt",
    "rxvt-unicode",
    "urxvt",
    "uxterm",
    "xterm",
];

const TERMINAL_DETECTION_HINTS: &[&str] = &[
    "alacritty",
    "ghostty",
    "gnome terminal",
    "gnome-terminal",
    "org.gnome.terminal",
    "kgx",
    "konsole",
    "kitty",
    "ptyxis",
    "wezterm",
    "xterm",
];

/// Every process's parent from `/proc/*/stat`, then the full details only
/// for descendants of `roots` (reading every process's fds is the slow part).
fn read_process_table(roots: &HashSet<u32>) -> Vec<ProcessInfo> {
    let Ok(entries) = fs::read_dir("/proc") else {
        return Vec::new();
    };
    let stats: Vec<(u32, u32, u64)> = entries
        .flatten()
        .filter_map(|e| {
            let pid = e.file_name().to_string_lossy().parse::<u32>().ok()?;
            let (ppid, start) = parse_stat(pid)?;
            Some((pid, ppid, start))
        })
        .collect();
    let parent: HashMap<u32, u32> = stats.iter().map(|(p, pp, _)| (*p, *pp)).collect();
    let under_root = |mut pid: u32| {
        for _ in 0..128 {
            if roots.contains(&pid) {
                return true;
            }
            match parent.get(&pid) {
                Some(pp) if *pp != 0 && *pp != pid => pid = *pp,
                _ => return false,
            }
        }
        false
    };
    stats
        .into_iter()
        .filter(|(pid, _, _)| under_root(*pid))
        .map(|(pid, ppid, start_ticks)| {
            let command_name = fs::read_to_string(format!("/proc/{pid}/comm"))
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| pid.to_string());
            ProcessInfo {
                pid,
                ppid,
                start_ticks,
                command_line: read_command_line(pid).unwrap_or_else(|| command_name.clone()),
                command_name,
                cwd: fs::read_link(format!("/proc/{pid}/cwd")).ok().map(path_to_string),
                tty_paths: read_tty_paths(pid),
            }
        })
        .collect()
}

fn parse_stat(pid: u32) -> Option<(u32, u64)> {
    parse_stat_contents(&fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)
}

fn parse_stat_contents(stat: &str) -> Option<(u32, u64)> {
    let close = stat.rfind(')')?;
    let fields: Vec<&str> = stat.get(close + 2..)?.split_whitespace().collect();
    Some((fields.get(1)?.parse().ok()?, fields.get(19)?.parse().ok()?))
}

fn read_command_line(pid: u32) -> Option<String> {
    let bytes = fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    let parts: Vec<String> = bytes
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .map(|p| String::from_utf8_lossy(p).into_owned())
        .collect();
    (!parts.is_empty()).then(|| parts.join(" "))
}

fn read_tty_paths(pid: u32) -> Vec<String> {
    let Ok(entries) = fs::read_dir(format!("/proc/{pid}/fd")) else {
        return Vec::new();
    };
    let mut paths: Vec<String> = entries
        .flatten()
        .filter_map(|e| fs::read_link(e.path()).ok())
        .map(path_to_string)
        .filter(|v| v.starts_with("/dev/pts/"))
        .collect();
    paths.sort();
    paths.dedup();
    paths
}

fn path_to_string(p: PathBuf) -> String {
    p.to_string_lossy().into_owned()
}

fn home_short(path: &str) -> String {
    match std::env::var("HOME") {
        Ok(h) if !h.is_empty() && (path == h || path.starts_with(&format!("{h}/"))) => {
            format!("~{}", &path[h.len()..])
        }
        _ => path.to_string(),
    }
}

fn clip(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(max).collect::<String>())
    }
}

/// One line for the window line of the view:
/// `tty=/dev/pts/3 running "cargo test" cwd=~/p`.
pub fn summary(c: &TerminalWindowContext) -> String {
    let p = c.active_process.as_ref().unwrap_or(&c.root_process);
    let mut out = format!("tty={} running {:?}", c.tty, clip(&p.command_line, 80));
    if p.pid != c.root_process.pid {
        out.push_str(&format!(" in {}", c.root_process.command_name));
    }
    if let Some(cwd) = &p.cwd {
        out.push_str(&format!(" cwd={}", home_short(cwd)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn terminal_window(id: u64, pid: u32) -> Window {
        Window {
            address: format!("0x{id:x}"),
            class: "com.mitchellh.ghostty".into(),
            title: "Ghostty".into(),
            pid,
            at: None,
            size: None,
            workspace: Some(1),
            monitor: Some(0),
            xwayland: false,
            stable_id: None,
            focus_history_id: None,
        }
    }

    fn process(pid: u32, ppid: u32, start_ticks: u64, name: &str, tty: Option<&str>) -> ProcessInfo {
        ProcessInfo {
            pid,
            ppid,
            start_ticks,
            command_name: name.into(),
            command_line: name.into(),
            cwd: Some("/home/user".into()),
            tty_paths: tty.into_iter().map(ToOwned::to_owned).collect(),
        }
    }

    #[test]
    fn assigns_terminal_sessions_by_window_and_pty_creation_order() {
        let windows = vec![terminal_window(11, 100), terminal_window(12, 100)];
        let processes = vec![
            process(100, 1, 1, "ghostty", None),
            process(200, 100, 10, "sh", Some("/dev/pts/0")),
            process(201, 200, 11, "zsh", Some("/dev/pts/0")),
            process(202, 201, 12, "claude", Some("/dev/pts/0")),
            process(300, 100, 20, "sh", Some("/dev/pts/1")),
            process(301, 300, 21, "zsh", Some("/dev/pts/1")),
            process(302, 301, 22, "codex", Some("/dev/pts/1")),
        ];
        let c = contexts_with_processes(&windows, &processes);
        let first = &c["0xb"];
        assert_eq!(first.tty, "/dev/pts/0");
        assert_eq!(first.active_process.as_ref().unwrap().command_name, "claude");
        assert_eq!(first.confidence, "heuristic");
        let second = &c["0xc"];
        assert_eq!(second.tty, "/dev/pts/1");
        assert_eq!(second.active_process.as_ref().unwrap().command_name, "codex");
        assert_eq!(
            summary(second),
            "tty=/dev/pts/1 running \"codex\" in sh cwd=/home/user"
        );
    }

    #[test]
    fn leaves_terminal_context_empty_when_window_session_counts_do_not_match() {
        let windows = vec![terminal_window(11, 100), terminal_window(12, 100)];
        let processes = vec![
            process(100, 1, 1, "ghostty", None),
            process(200, 100, 10, "sh", Some("/dev/pts/0")),
            process(201, 200, 11, "zsh", Some("/dev/pts/0")),
        ];
        assert!(contexts_with_processes(&windows, &processes).is_empty());
    }

    #[test]
    fn detects_terminals_by_class_and_title() {
        let mut w = terminal_window(1, 1);
        for class in [
            "Alacritty",
            "kitty",
            "org.gnome.Ptyxis",
            "org.codeberg.dnkl.foot.desktop",
            "custom-ghostty-profile",
        ] {
            w.class = class.into();
            assert!(looks_like_terminal_window(&w), "{class}");
        }
        w.class = "chromium".into();
        w.title = "Cart | eBay - Chromium".into();
        assert!(!looks_like_terminal_window(&w));
    }

    #[test]
    fn a_terminal_under_another_app_id_is_known_by_its_process() {
        // A copy of `sleep` named like the terminal stands in for `foot --app-id=notes`.
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target")
            .join(format!("comm-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::copy("/bin/sleep", dir.join("foot")).unwrap();
        let mut child = std::process::Command::new(dir.join("foot"))
            .arg("30")
            .spawn()
            .unwrap();
        let mut w = terminal_window(1, child.id());
        w.class = "notes".into();
        w.title = "notes".into();
        let found = is_terminal(&w);
        w.pid = std::process::id();
        let other = is_terminal(&w);
        w.title = "Hello Kitty terminal shop".into();
        let titled = is_terminal(&w);
        child.kill().unwrap();
        child.wait().unwrap();
        fs::remove_dir_all(&dir).unwrap();
        assert!(found && !other && !titled);
    }

    #[test]
    fn parses_proc_stat_with_parenthesized_command() {
        let stat = "123 (cmd with spaces) S 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 12345 26";
        assert_eq!(parse_stat_contents(stat), Some((7, 12345)));
    }
}
