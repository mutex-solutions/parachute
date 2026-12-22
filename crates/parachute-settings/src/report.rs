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

/// One line that sums the checks up.
pub fn summary(checks: &[Check]) -> String {
    let n = |s: Status| checks.iter().filter(|c| c.status == s).count();
    let mut parts = vec![format!("{} passed", n(Status::Ok))];
    for (status, word) in [
        (Status::Fail, "failed"),
        (Status::Warn, "warnings"),
        (Status::Skip, "skipped"),
    ] {
        if n(status) > 0 {
            parts.push(format!("{} {word}", n(status)));
        }
    }
    parts.join(" · ")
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
        assert_eq!(summary(&checks), "1 passed · 1 warnings · 1 skipped");
        assert!(text(&checks).contains("! Keys: not bound\n    fix: run"));
        assert_eq!(parse("error: unrecognized subcommand 'demo'"), None);
        assert_eq!(parse("{\"steps\":[]}"), None);
    }
}
