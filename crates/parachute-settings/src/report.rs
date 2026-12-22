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
    /// The stable name in the report, e.g. `model endpoint`.
    pub id: String,
    /// The name people read.
    pub name: String,
    pub status: Status,
    pub detail: String,
    pub fix: Option<String>,
    /// The technical detail (the command, the window, the number of elements).
    pub note: Option<String>,
}

/// One entry of the report: `{id, label?, status, detail, fix?, note?}`.
fn check(item: &serde_json::Value) -> Option<Check> {
    let text = |k: &str| item.get(k).and_then(|v| v.as_str()).map(str::to_string);
    let status = match item.get("status")?.as_str()? {
        "ok" => Status::Ok,
        "warn" => Status::Warn,
        "fail" => Status::Fail,
        "skip" => Status::Skip,
        _ => return None,
    };
    let id = text("id")?;
    Some(Check {
        name: text("label").unwrap_or_else(|| title(&id)),
        id,
        status,
        detail: text("detail").unwrap_or_default(),
        fix: text("fix"),
        note: text("note"),
    })
}

/// Parse the JSON report: an object whose `steps` or `checks` is a list of checks. `None`
/// when the text is not such a report.
pub fn parse(text: &str) -> Option<Vec<Check>> {
    let start = text.find('{')?;
    // Other output may follow the object.
    let value = serde_json::Deserializer::from_str(&text[start..])
        .into_iter::<serde_json::Value>()
        .next()?
        .ok()?;
    let list = value.get("steps").or_else(|| value.get("checks"))?.as_array()?;
    let checks: Vec<Check> = list.iter().filter_map(check).collect();
    (!checks.is_empty()).then_some(checks)
}

/// One line of `parachute demo --json --progress`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Progress {
    /// A step starts.
    Running { name: String, what: String },
    /// A step ended.
    Finished(Check),
}

/// Read one progress line; `None` for the final report and for anything else.
pub fn progress(line: &str) -> Option<Progress> {
    let v: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
    let text = |k: &str| v.get(k).and_then(|t| t.as_str()).map(str::to_string);
    if v.get("status")?.as_str()? == "running" {
        let id = text("id")?;
        return Some(Progress::Running {
            name: text("label").unwrap_or_else(|| title(&id)),
            what: text("detail").unwrap_or_default(),
        });
    }
    check(&v).map(Progress::Finished)
}

/// The page of this window where a check can be put right, and the button's text.
pub fn page_for(id: &str, detail: &str) -> Option<(&'static str, &'static str)> {
    match id {
        // The switch is on the Checker page, the key on Setup.
        "typesafe" if detail.starts_with("Switched off") => Some(("checker", "Open Checker")),
        "model" | "model endpoint" | "voice" | "speech server" | "elevenlabs" | "typesafe" => {
            Some(("setup", "Open Setup"))
        }
        _ => None,
    }
}

/// `screen_read` or `screen-read` as "Screen read".
fn title(id: &str) -> String {
    let mut s = id.replace(['_', '-'], " ");
    if let Some(c) = s.get_mut(0..1) {
        c.make_ascii_uppercase();
    }
    s
}

/// The line on top of a report: "3 of 3 passed · 1 not set up · 4.1 s". What is not set up
/// was not tested, so it does not count against the rest.
pub fn headline(checks: &[Check], seconds: f64) -> String {
    let n = |s: Status| checks.iter().filter(|c| c.status == s).count();
    let mut parts = vec![format!(
        "{} of {} passed",
        n(Status::Ok),
        checks.len() - n(Status::Skip)
    )];
    if n(Status::Fail) > 0 {
        parts.push(format!("{} to fix", n(Status::Fail)));
    }
    if n(Status::Warn) > 0 {
        parts.push(format!("{} to look at", n(Status::Warn)));
    }
    if n(Status::Skip) > 0 {
        parts.push(format!("{} not set up", n(Status::Skip)));
    }
    parts.push(format!("{seconds:.1} s"));
    parts.join(" · ")
}

/// True when nothing failed.
pub fn passed(checks: &[Check]) -> bool {
    checks.iter().all(|c| c.status != Status::Fail)
}

/// The checks as plain text, for "Copy report".
pub fn text(checks: &[Check]) -> String {
    checks
        .iter()
        .map(|c| {
            let more = |label: &str, t: &Option<String>| {
                t.as_deref()
                    .map(|t| format!("\n    {label}: {t}"))
                    .unwrap_or_default()
            };
            format!(
                "{} {}: {}{}{}\n",
                c.status.mark(),
                c.name,
                c.detail,
                more("fix", &c.fix),
                more("note", &c.note)
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_report() {
        let json = r#"{"steps":[{"id":"screen_read","status":"ok","detail":"Read 412 elements.","ms":31},
            {"id":"keys","label":"Hot keys","status":"warn","detail":"Not on.","fix":"parachute setup bindings","note":"n"},
            {"id":"model","status":"skip","detail":"No AI in the self-test."}]}
            "#;
        let checks = parse(json).unwrap();
        assert_eq!(checks.len(), 3);
        assert_eq!(checks[0].name, "Screen read");
        assert_eq!(checks[1].name, "Hot keys");
        assert_eq!(checks[1].status, Status::Warn);
        assert!(
            text(&checks).contains("! Hot keys: Not on.\n    fix: parachute setup bindings\n    note: n")
        );
        assert_eq!(parse("error: unrecognized subcommand 'demo'"), None);
        assert_eq!(parse("{\"steps\":[]}"), None);
        assert_eq!(
            headline(&checks, 4.12),
            "1 of 2 passed · 1 to look at · 1 not set up · 4.1 s"
        );
        assert!(passed(&checks));
        assert_eq!(page_for("speech server", ""), Some(("setup", "Open Setup")));
        assert_eq!(page_for("tmux", ""), None);
    }

    #[test]
    fn progress_lines_are_told_apart() {
        let running = r#"{"id":"app","label":"App","status":"running","detail":"Opening an app"}"#;
        assert_eq!(
            progress(running),
            Some(Progress::Running {
                name: "App".into(),
                what: "Opening an app".into()
            })
        );
        let done = progress(r#"{"id":"app","label":"App","status":"ok","detail":"Opened it."}"#);
        assert!(matches!(done, Some(Progress::Finished(c)) if c.status == Status::Ok));
        assert_eq!(progress(r#"{"ok":true,"steps":[]}"#), None);
        assert_eq!(progress("noise"), None);
    }
}
