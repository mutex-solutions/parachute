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
            Status::Skip => "–",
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
    /// The name people read, e.g. `Screen reading`.
    pub label: String,
    pub status: Status,
    /// What was found.
    pub detail: String,
    /// What to do about it (for warnings and failures): one sentence or command per line.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
    /// The technical detail (the command, the window, the number of elements): in the JSON
    /// and in the Settings window's tooltip, not in the terminal.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// How long it took (demo steps and network checks).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ms: Option<u64>,
}

/// The name shown for a check.
fn label(id: &str) -> String {
    let known = match id {
        "accessibility" => "Screen reading",
        "tmux" | "terminal" => "Terminal",
        "model endpoint" => "Model server",
        "typesafe" => "TypeSafe Jev",
        "elevenlabs" => "ElevenLabs",
        "config" => "Settings file",
        "settings" => "Old env file",
        _ => "",
    };
    if !known.is_empty() {
        return known.to_string();
    }
    let mut c = id.chars();
    c.next()
        .map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}

/// How wide the names' column is.
const NAME: usize = 15;
/// Where the text starts: the margin, the mark and the names' column.
const INDENT: usize = 4 + NAME + 1;

/// Stands for a space that is not a place to break a line.
const GLUE: char = '\u{1}';

/// `text` in lines of at most `width` characters, broken between words. A longer word
/// stays whole.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    // A menu path ("Settings → Voice") and what is joined with `GLUE` stay on one line.
    let text = text.replace(" → ", &format!("{GLUE}→{GLUE}"));
    for word in text.split_whitespace() {
        let line = lines.last_mut().map_or(0, |l| l.chars().count());
        if line > 0 && line + 1 + word.chars().count() > width {
            lines.push(word.to_string());
        } else if let Some(l) = lines.last_mut() {
            if line > 0 {
                l.push(' ');
            }
            l.push_str(word);
        }
    }
    for l in &mut lines {
        *l = l.replace(GLUE, " ");
    }
    lines
}

/// A duration as people read it: `90 ms`, `1.4 s`.
pub fn time(ms: u64) -> String {
    if ms < 1000 {
        format!("{ms} ms")
    } else {
        format!("{:.1} s", ms as f64 / 1000.0)
    }
}

/// How wide the terminal is; 100 when the output is not a terminal. Text wider than 100 is
/// hard to read, so that is also the most.
pub fn width() -> usize {
    rustix::termios::tcgetwinsize(std::io::stdout())
        .map_or(100, |w| usize::from(w.ws_col))
        .clamp(50, 100)
}

impl Line {
    pub fn new(id: &str, status: Status, detail: impl Into<String>) -> Self {
        Self {
            id: id.to_string(),
            label: label(id),
            status,
            detail: detail.into(),
            fix: None,
            note: None,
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

    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into());
        self
    }

    pub fn ms(mut self, ms: u64) -> Self {
        self.ms = Some(ms);
        self
    }

    /// The line as text: the mark, the name and what was found, wrapped to `width`; under
    /// it, for a problem, the fix. The fix's first line is prose or one command; the lines
    /// after it are commands and are never broken, so they can be copied.
    pub fn render(&self, color: bool, width: usize) -> String {
        let paint = |code: &'static str| if color { code } else { "" };
        let off = paint("\x1b[0m");
        let pad = " ".repeat(INDENT);
        let room = width.saturating_sub(INDENT).max(20);
        let time = self.ms.map(time).unwrap_or_default();
        // The time stays with the last word.
        let detail = if time.is_empty() {
            self.detail.clone()
        } else {
            let time = time.replace(' ', &GLUE.to_string());
            format!("{}{GLUE}{GLUE}{time}", self.detail.trim_end())
        };
        let mut text = wrap(&detail, room);
        if let Some(l) = text.last_mut().filter(|_| !time.is_empty()) {
            let words = l.len() - time.len();
            l.insert_str(words, paint("\x1b[2m"));
            l.push_str(off);
        }
        let mut out = format!(
            "  {}{}{off} {}{:<NAME$}{off} {}\n",
            paint(self.status.color()),
            self.status.mark(),
            paint("\x1b[1m"),
            self.label,
            text.join(&format!("\n{pad}"))
        );
        for (i, l) in self.fix.iter().flat_map(|f| f.lines()).enumerate() {
            let shown = if i == 0 {
                wrap(l, room.saturating_sub(2)).join(&format!("\n{pad}  "))
            } else {
                l.to_string()
            };
            let lead = if i == 0 { "→" } else { " " };
            out.push_str(&format!("{pad}{}{lead} {shown}{off}\n", paint("\x1b[36m")));
        }
        out
    }
}

/// True when no line failed. Warnings do not fail a run.
pub fn all_ok(lines: &[Line]) -> bool {
    lines.iter().all(|l| l.status != Status::Fail)
}

/// The last line of a report: `7 of 8 passed · 1 to fix · 2 not set up`, the same words as
/// on the Self-test page. What is not set up was not tried, so it is not counted.
pub fn summary(lines: &[Line]) -> String {
    let count = |s: Status| lines.iter().filter(|l| l.status == s).count();
    let mut parts = vec![format!(
        "{} of {} passed",
        count(Status::Ok),
        lines.len() - count(Status::Skip)
    )];
    for (status, word) in [
        (Status::Fail, "to fix"),
        (Status::Warn, "to look at"),
        (Status::Skip, "not set up"),
    ] {
        if count(status) > 0 {
            parts.push(format!("{} {word}", count(status)));
        }
    }
    parts.join(" · ")
}

/// Text in bold when the output has colours.
pub fn bold(text: &str, color: bool) -> String {
    if color {
        format!("\x1b[1m{text}\x1b[0m")
    } else {
        text.to_string()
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
        let text = l.render(false, 100);
        assert!(
            text.starts_with("  ✗ Keyboard        cannot open /dev/uinput\n"),
            "{text}"
        );
        assert!(
            text.contains("\n                    → sudo modprobe uinput\n"),
            "{text}"
        );
        assert!(
            text.contains("\n                      then log in again\n"),
            "{text}"
        );
        assert_eq!(
            Line::ok("tmux", "tmux 3.5").ms(12).render(false, 100),
            "  ✓ Terminal        tmux 3.5  12 ms\n"
        );
        assert!(
            Line::ok("tmux", "x")
                .render(true, 100)
                .contains("\x1b[32m✓\x1b[0m")
        );
        assert_eq!(time(1390), "1.4 s");
    }

    #[test]
    fn long_text_is_wrapped_under_itself() {
        let l = Line::ok("desktop", "one two three four five six seven eight nine ten").ms(5);
        for line in l.render(false, 50).lines() {
            assert!(line.chars().count() <= 50, "{line}");
        }
        assert_eq!(wrap("a bb ccc", 4), ["a bb", "ccc"]);
        assert_eq!(
            wrap("https://a.long/address x", 5),
            ["https://a.long/address", "x"]
        );
    }

    #[test]
    fn only_failures_fail_a_report() {
        let mut lines = vec![
            Line::ok("a", ""),
            Line::warn("b", "", "do x"),
            Line::skip("c", ""),
        ];
        assert!(all_ok(&lines));
        assert_eq!(summary(&lines), "1 of 2 passed · 1 to look at · 1 not set up");
        lines.push(Line::fail("d", "", "do y"));
        assert!(!all_ok(&lines));
        assert_eq!(
            summary(&lines),
            "1 of 3 passed · 1 to fix · 1 to look at · 1 not set up"
        );
        let j = json("checks", &lines);
        assert_eq!(j["ok"], false);
        assert_eq!(j["checks"][1]["status"], "warn");
        assert_eq!(j["checks"][1]["fix"], "do x");
        assert!(j["checks"][0].get("fix").is_none());
    }
}
