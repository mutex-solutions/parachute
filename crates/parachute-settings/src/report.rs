//! Reading the result of `parachute demo --json` and `parachute doctor --json`: a list of
//! checks, each with a status, what was found and how to fix it. No GTK here.

/// How one check ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Ok,
    Warn,
    Fail,
    Skip,
}

impl Status {
    /// The mark shown in front of the check.
    pub fn mark(self) -> &'static str {
        match self {
            Status::Ok => "✓",
            Status::Warn => "!",
            Status::Fail => "✗",
            Status::Skip => "–",
        }
    }
    /// The style class for the mark.
    pub fn class(self) -> &'static str {
        match self {
            Status::Ok => "check-ok",
            Status::Warn => "check-warn",
            Status::Fail => "check-bad",
            Status::Skip => "check-skip",
        }
    }
}

/// One check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub name: String,
    pub status: Status,
    pub detail: String,
    pub fix: Option<String>,
}

/// Parse the JSON report: an object whose `steps` or `checks` is a list of
/// `{id, status, detail, fix?}`. `None` when the text is not such a report.
pub fn parse(text: &str) -> Option<Vec<Check>> {
    let start = text.find('{')?;
    let value: serde_json::Value = serde_json::from_str(text[start..].trim()).ok()?;
    let list = value.get("steps").or_else(|| value.get("checks"))?.as_array()?;
    let checks: Vec<Check> = list
        .iter()
        .filter_map(|item| {
            let status = match item.get("status")?.as_str()? {
                "ok" => Status::Ok,
                "warn" => Status::Warn,
                "fail" => Status::Fail,
                _ => Status::Skip,
            };
            Some(Check {
                name: title(item.get("id")?.as_str()?),
                status,
                detail: item
                    .get("detail")
                    .and_then(|d| d.as_str())
                    .unwrap_or("")
                    .to_string(),
                fix: item.get("fix").and_then(|d| d.as_str()).map(str::to_string),
            })
        })
        .collect();
    (!checks.is_empty()).then_some(checks)
}

/// `screen_read` or `screen-read` as "Screen read".
fn title(id: &str) -> String {
    let mut s = id.replace(['_', '-'], " ");
    if let Some(c) = s.get_mut(0..1) {
        c.make_ascii_uppercase();
    }
    s
}

/// The line on top of a report: "3 of 4 passed · 1 skipped · 4.1 s".
pub fn headline(checks: &[Check], seconds: f64) -> String {
    let n = |s: Status| checks.iter().filter(|c| c.status == s).count();
    let mut parts = vec![format!("{} of {} passed", n(Status::Ok), checks.len())];
    for (status, word) in [
        (Status::Fail, "failed"),
        (Status::Warn, "need you"),
        (Status::Skip, "skipped"),
    ] {
        if n(status) > 0 {
            parts.push(format!("{} {word}", n(status)));
        }
    }
    parts.push(format!("{seconds:.1} s"));
    parts.join(" · ")
}

/// True when every check passed: nothing failed, nothing was skipped, nothing needs you.
pub fn all_ok(checks: &[Check]) -> bool {
    checks.iter().all(|c| c.status == Status::Ok)
}

/// True when nothing failed.
pub fn passed(checks: &[Check]) -> bool {
    checks.iter().all(|c| c.status != Status::Fail)
}

/// The longest text a row shows: two lines in the window at its normal width.
const SHORT_MAX: usize = 150;

/// What a row shows of a check: one line of the report, never cut in the middle of a word and
/// never ending in "…". A text longer than [`SHORT_MAX`] characters ends at its last whole
/// clause (the whole text is in the tooltip and in "Copy report"). A skipped or failed check
/// says what to do when the report has a fix.
pub fn short(check: &Check) -> String {
    // A passed check of the self-test in plain words; the report's own wording (the
    // literal command and what came back) is in the tooltip and in "Copy report".
    if check.status == Status::Ok {
        match check.name.as_str() {
            "Terminal" => return "ran a command in a terminal and read the result back".into(),
            "Keyboard" => return "typed into its own terminal window and read the text back".into(),
            _ => {}
        }
    }
    let text = match (&check.fix, check.status) {
        (Some(fix), Status::Skip) => format!("skipped: {fix}"),
        (Some(fix), Status::Fail | Status::Warn) => fix.clone(),
        _ => check.detail.clone(),
    };
    // Backticks are how the report quotes a command; a row is plain text.
    let line = text.lines().next().unwrap_or("").trim().replace('`', "");
    if line.chars().count() <= SHORT_MAX {
        return line;
    }
    let head: String = line.chars().take(SHORT_MAX).collect();
    // The last clause boundary in the second half, else the last word boundary.
    let cut = ["; ", ". ", ", ", " and ", " but "]
        .iter()
        .filter_map(|sep| head.rfind(sep))
        .filter(|at| *at >= head.len() / 2)
        .max()
        .or_else(|| head.rfind(' '))
        .unwrap_or(head.len());
    head[..cut].trim_end_matches([',', ';', '.', ' ']).to_string()
}

/// A plain sentence for a problem people meet often, shown instead of the raw detail (which
/// stays in the tooltip and in "Copy report"). `None`: show the detail.
pub fn lead(check: &Check) -> Option<&'static str> {
    if check.status == Status::Ok || !check.name.to_lowercase().contains("voice") {
        return None;
    }
    let d = check.detail.to_lowercase();
    if d.contains("no speech backend") {
        Some("No voice set up yet. Add a speech server or a key on the Voice page.")
    } else if d.contains("connect") || d.contains("refused") || d.contains("timed out") {
        Some("The speech server does not answer. Check its address on the Voice page.")
    } else if d.contains("401") || d.contains("403") || d.contains("unauthorized") {
        Some("The speech server refused the key. Check it on the Voice page.")
    } else {
        None
    }
}

/// The checks as plain text, for "Copy report".
pub fn text(checks: &[Check]) -> String {
    checks
        .iter()
        .map(|c| {
            let fix = c
                .fix
                .as_deref()
                .map(|f| format!("\n    fix: {f}"))
                .unwrap_or_default();
            format!("{} {}: {}{fix}\n", c.status.mark(), c.name, c.detail)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_report() {
        let json = r#"{"steps":[{"id":"screen_read","status":"ok","detail":"412 nodes","ms":31},
            {"id":"keys","status":"warn","detail":"not bound","fix":"run parachute setup bindings"},
            {"id":"model","status":"skip","detail":"no AI in the self-test"}]}"#;
        let checks = parse(json).unwrap();
        assert_eq!(checks.len(), 3);
        assert_eq!(checks[0].name, "Screen read");
        assert_eq!(checks[1].status, Status::Warn);
        assert_eq!(checks[1].fix.as_deref(), Some("run parachute setup bindings"));
        assert!(text(&checks).contains("! Keys: not bound\n    fix: run"));
        assert_eq!(parse("error: unrecognized subcommand 'demo'"), None);
        assert_eq!(parse("{\"steps\":[]}"), None);
        assert_eq!(
            headline(&checks, 4.12),
            "1 of 3 passed · 1 need you · 1 skipped · 4.1 s"
        );
        assert!(passed(&checks));
        assert!(!all_ok(&checks));
        assert_eq!(short(&checks[0]), "412 nodes");
        assert_eq!(short(&checks[1]), "run parachute setup bindings");
        let long = Check {
            name: "X".into(),
            status: Status::Ok,
            detail: "a".repeat(200),
            fix: None,
        };
        assert_eq!(short(&long).chars().count(), 150);
        let wordy = Check {
            name: "Screen read".into(),
            status: Status::Ok,
            detail: format!(
                "ran `echo parachute-selftest` in tmux session `parachute` and read it back, {}; closed it",
                "then waited ".repeat(9)
            ),
            fix: None,
        };
        let shown = short(&wordy);
        assert!(shown.starts_with("ran echo parachute-selftest in tmux session parachute"));
        assert!(shown.chars().count() <= 150 && !shown.ends_with('…'));
        assert!(shown.ends_with("waited") || shown.ends_with("then"), "{shown}");
        let terminal = Check {
            detail: "ran `echo parachute-selftest-$((50863+7694))` in tmux session `parachute` and read back parachute-selftest-58557".into(),
            ..wordy
        };
        assert!(short(&terminal).ends_with("read back parachute-selftest-58557"));
        let plain = Check {
            name: "Terminal".into(),
            ..terminal
        };
        assert_eq!(
            short(&plain),
            "ran a command in a terminal and read the result back"
        );
        let voice = |detail: &str, status| Check {
            name: "Voice".into(),
            status,
            detail: detail.into(),
            fix: None,
        };
        assert_eq!(
            lead(&voice("no speech backend (set SPEECH_BASE_URL)", Status::Skip)),
            Some("No voice set up yet. Add a speech server or a key on the Voice page.")
        );
        assert!(lead(&voice("request failed: Connection refused", Status::Fail)).is_some());
        assert_eq!(lead(&voice("spoke 1.2 s", Status::Ok)), None);
        assert_eq!(lead(&checks[1]), None);
    }
}
