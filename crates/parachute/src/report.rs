//! Result lines shared by `parachute doctor` and `parachute demo`: one line per
//! check, with a mark, what was found and, when something is wrong, how to fix it.

use serde::Serialize;

/// How one check or demo step ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Works.
    Ok,
    /// Works in part, or something optional is missing.
    Warn,
    /// Broken: the command exits non-zero.
    Fail,
    /// Not set up and not needed, or not applicable here.
    Skip,
}

impl Status {
    /// The mark printed in front of the line.
    pub fn mark(self) -> &'static str {
        match self {
            Status::Ok => "✓",
            Status::Warn => "!",
            Status::Fail => "✗",
            Status::Skip => "-",
        }
    }

    fn color(self) -> &'static str {
        match self {
            Status::Ok => "\x1b[32m",
            Status::Warn => "\x1b[33m",
            Status::Fail => "\x1b[31m",
            Status::Skip => "\x1b[2m",
        }
    }
}

/// One check of `doctor` or one step of `demo`.
#[derive(Debug, Clone, Serialize)]
pub struct Line {
    /// Short stable name, e.g. `keyboard`.
    pub id: String,
    pub status: Status,
    /// What was found.
    pub detail: String,
    /// What to do about it (for warnings and failures).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
    /// How long it took (demo steps and network checks).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ms: Option<u64>,
}

impl Line {
    pub fn new(id: &str, status: Status, detail: impl Into<String>) -> Self {
        Self {
            id: id.to_string(),
            status,
            detail: detail.into(),
            fix: None,
            ms: None,
        }
    }

    pub fn ok(id: &str, detail: impl Into<String>) -> Self {
        Self::new(id, Status::Ok, detail)
    }

    pub fn warn(id: &str, detail: impl Into<String>, fix: impl Into<String>) -> Self {
        Self::new(id, Status::Warn, detail).fix(fix)
    }

    pub fn fail(id: &str, detail: impl Into<String>, fix: impl Into<String>) -> Self {
        Self::new(id, Status::Fail, detail).fix(fix)
    }

    pub fn skip(id: &str, detail: impl Into<String>) -> Self {
        Self::new(id, Status::Skip, detail)
    }

    pub fn fix(mut self, fix: impl Into<String>) -> Self {
        self.fix = Some(fix.into());
        self
    }

    pub fn ms(mut self, ms: u64) -> Self {
        self.ms = Some(ms);
        self
    }

    /// The line as text: `✓ keyboard       uinput`, and an indented `fix:` line under it.
    pub fn render(&self, color: bool) -> String {
        let (on, off) = if color {
            (self.status.color(), "\x1b[0m")
        } else {
            ("", "")
        };
        let time = self.ms.map(|ms| format!(" ({ms} ms)")).unwrap_or_default();
        let mut out = format!(
            "{on}{}{off} {:<14} {}{time}\n",
            self.status.mark(),
            self.id,
            self.detail
        );
        if let Some(fix) = &self.fix {
            for (i, l) in fix.lines().enumerate() {
                let lead = if i == 0 { "fix:" } else { "    " };
                out.push_str(&format!("  {:<14} {lead} {l}\n", ""));
            }
        }
        out
    }
}

/// True when no line failed. Warnings do not fail a run.
pub fn all_ok(lines: &[Line]) -> bool {
    lines.iter().all(|l| l.status != Status::Fail)
}

/// `1 failed, 2 warnings` for the last line of a report.
pub fn summary(lines: &[Line]) -> String {
    let count = |s: Status| lines.iter().filter(|l| l.status == s).count();
    let (ok, warn, fail) = (count(Status::Ok), count(Status::Warn), count(Status::Fail));
    let plural = |n: usize| if n == 1 { "" } else { "s" };
    match (fail, warn) {
        (0, 0) => format!("{ok} ok"),
        (0, w) => format!("{ok} ok, {w} warning{}", plural(w)),
        (f, 0) => format!("{f} failed, {ok} ok"),
        (f, w) => format!("{f} failed, {w} warning{}, {ok} ok", plural(w)),
    }
}

/// The whole report as one JSON object: `{"ok": bool, "<key>": [lines]}`.
pub fn json(key: &str, lines: &[Line]) -> serde_json::Value {
    serde_json::json!({"ok": all_ok(lines), key: lines})
}

/// Colour only for a terminal, and not when `NO_COLOR` is set.
pub fn use_color() -> bool {
    std::io::IsTerminal::is_terminal(&std::io::stdout()) && std::env::var_os("NO_COLOR").is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_render_with_a_mark_and_an_indented_fix() {
        let l = Line::fail(
            "keyboard",
            "cannot open /dev/uinput",
            "sudo modprobe uinput\nthen log in again",
        );
        let text = l.render(false);
        assert!(
            text.starts_with("✗ keyboard       cannot open /dev/uinput\n"),
            "{text}"
        );
        assert!(text.contains("fix: sudo modprobe uinput\n"), "{text}");
        assert!(text.contains("     then log in again\n"), "{text}");
        assert_eq!(
            Line::ok("tmux", "tmux 3.5").ms(12).render(false),
            "✓ tmux           tmux 3.5 (12 ms)\n"
        );
        assert!(Line::ok("tmux", "x").render(true).contains("\x1b[32m✓\x1b[0m"));
    }

    #[test]
    fn only_failures_fail_a_report() {
        let mut lines = vec![
            Line::ok("a", ""),
            Line::warn("b", "", "do x"),
            Line::skip("c", ""),
        ];
        assert!(all_ok(&lines));
        assert_eq!(summary(&lines), "1 ok, 1 warning");
        lines.push(Line::fail("d", "", "do y"));
        assert!(!all_ok(&lines));
        assert_eq!(summary(&lines), "1 failed, 1 warning, 1 ok");
        let j = json("checks", &lines);
        assert_eq!(j["ok"], false);
        assert_eq!(j["checks"][1]["status"], "warn");
        assert_eq!(j["checks"][1]["fix"], "do x");
        assert!(j["checks"][0].get("fix").is_none());
    }
}
