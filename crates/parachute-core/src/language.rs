use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

#[derive(Debug, Default, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Query {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    /// Case-insensitive substring of the name. For waiting on content not seen yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name_contains: Option<String>,
    /// For an action target: which of several identical matches, counted from 1 in view
    /// order. Without it an action needs exactly one match.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nth: Option<u32>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Predicate {
    Exists(Query),
    Focus(Query),
    Window(String),
    File(String),
    /// The agent terminal's recent output contains this text.
    Output(String),
    All(Vec<Predicate>),
    Any(Vec<Predicate>),
    Not(Box<Predicate>),
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Click,
    /// Press and hold (touch screens): selects a list row or opens its context menu.
    LongClick,
    Focus,
    SetValue(String),
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Step {
    Act {
        window: String,
        target: Query,
        action: Action,
    },
    Key {
        window: String,
        chord: String,
    },
    /// Type text with the keyboard into the focused control of this window.
    Type {
        window: String,
        text: String,
    },
    Open(String),
    /// Bring an already open window or app to the front (by app name or window title).
    Switch(String),
    Call(String),
    /// Run a shell command in the agent's own terminal session (Linux).
    Shell(String),
    Assert(Predicate),
    WaitUntil {
        test: Predicate,
        timeout_ms: u64,
        #[serde(default)]
        stable_ms: u64,
    },
    If {
        test: Predicate,
        then: Vec<Step>,
        #[serde(default, rename = "else")]
        otherwise: Vec<Step>,
    },
    While {
        test: Predicate,
        max: u32,
        body: Vec<Step>,
    },
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    version: u32,
    steps: Vec<Step>,
    goal: Predicate,
}

/// Constructible only through validation. The final instruction is the goal assertion.
#[derive(Debug)]
pub struct Program(pub(crate) Vec<Step>);

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Repair {
    failure: u32,
    #[serde(default)]
    replace_action: bool,
    steps: Vec<Step>,
}

#[derive(Debug)]
pub struct Patch(Repair);

/// The longest text a step may type, set or run, in characters. The planner is told 8000.
const MAX_TEXT: usize = 8192;
/// The longest name, window title, path or other string, in bytes.
const MAX_NAME: usize = 1024;

// Serde structs also accept positional arrays. Reject these and explicit nulls
// before typed decoding; decode the original text so duplicate fields still fail.
fn shape(v: &Value, key: &str, depth: usize) -> Result<(), String> {
    if depth > 40 {
        return Err("JSON nesting exceeds 40".into());
    }
    match v {
        Value::Object(map) => {
            for (k, child) in map {
                shape(child, k, depth + 1)?;
            }
        }
        Value::Array(items) if matches!(key, "steps" | "body" | "then" | "else" | "all" | "any") => {
            for item in items {
                shape(item, "", depth + 1)?;
            }
        }
        Value::Array(_) | Value::Null => return Err(format!("unexpected array or null at {key}")),
        Value::String(s) if s.contains('\0') => return Err("a text contains a NUL character".into()),
        // A text the agent writes; `type` names the text of a type step `text`.
        Value::String(s) if matches!(key, "text" | "set_value" | "shell") => {
            let n = s.chars().count();
            if n > MAX_TEXT {
                return Err(format!(
                    "a text of {n} characters is too long (at most {MAX_TEXT}); split it into more than one type step"
                ));
            }
        }
        Value::String(s) if s.len() > MAX_NAME => {
            return Err(format!(
                "a name of {} bytes is too long (at most {MAX_NAME})",
                s.len()
            ));
        }
        _ => {}
    }
    Ok(())
}

fn decode<T: DeserializeOwned>(src: &str) -> Result<T, String> {
    if src.len() > 65536 {
        return Err("document exceeds 64 KiB".into());
    }
    let value: Value = serde_json::from_str(src).map_err(|e| e.to_string())?;
    shape(&value, "", 0)?;
    serde_json::from_str(src).map_err(|e| e.to_string())
}

fn nonempty(s: &str) -> Result<(), String> {
    if s.trim().is_empty() {
        Err("blank identifier".into())
    } else {
        Ok(())
    }
}

impl Query {
    pub fn parse(src: &str) -> Result<Self, String> {
        let q: Self = decode(src)?;
        q.validate()?;
        Ok(q)
    }

    fn validate(&self) -> Result<(), String> {
        if self.role.is_none() && self.name.is_none() && self.name_contains.is_none() {
            return Err("query requires role, name or name_contains".into());
        }
        for s in [&self.role, &self.name, &self.state, &self.name_contains]
            .into_iter()
            .flatten()
        {
            nonempty(s)?;
        }
        if self.nth == Some(0) {
            return Err("nth counts from 1".into());
        }
        Ok(())
    }
}

impl Predicate {
    pub fn parse(src: &str) -> Result<Self, String> {
        let p: Self = decode(src)?;
        p.validate(1)?;
        Ok(p)
    }

    fn validate(&self, depth: u32) -> Result<(), String> {
        if depth > 8 {
            return Err("predicate depth exceeds 8".into());
        }
        match self {
            Self::Exists(q) | Self::Focus(q) => q.validate(),
            // A blank window means "no window is in front" (an empty desktop), so that
            // `{"not":{"window":""}}` can wait for the first window to appear.
            Self::Window(_) => Ok(()),
            Self::File(s) | Self::Output(s) => nonempty(s),
            Self::Not(p) => p.validate(depth + 1),
            Self::All(ps) | Self::Any(ps) => {
                if !(1..=16).contains(&ps.len()) {
                    return Err("expected 1..16 predicates".into());
                }
                ps.iter().try_for_each(|p| p.validate(depth + 1))
            }
        }
    }
}

fn validate(steps: &[Step], depth: u32, remaining: &mut usize) -> Result<(), String> {
    if depth > 8 || steps.len() > *remaining {
        return Err("step count or depth exceeded".into());
    }
    *remaining -= steps.len();
    for (i, step) in steps.iter().enumerate() {
        let mut check = || -> Result<(), String> {
            match step {
                Step::Act { window, target, .. } => {
                    nonempty(window)?;
                    target.validate()
                }
                Step::Key { window, chord } => {
                    nonempty(window)?;
                    nonempty(chord)
                }
                Step::Type { window, text } => {
                    nonempty(window)?;
                    // White space is text like any other.
                    if text.is_empty() {
                        return Err("empty text".into());
                    }
                    Ok(())
                }
                Step::Open(s) | Step::Switch(s) | Step::Call(s) | Step::Shell(s) => nonempty(s),
                Step::Assert(p) => p.validate(1),
                Step::WaitUntil {
                    test,
                    timeout_ms,
                    stable_ms,
                } => {
                    if !(1..=60_000).contains(timeout_ms) || stable_ms > timeout_ms {
                        return Err("require stable_ms <= timeout_ms and timeout_ms in 1..60000".into());
                    }
                    test.validate(1)
                }
                Step::If {
                    test,
                    then,
                    otherwise,
                } => {
                    test.validate(1)?;
                    validate(then, depth + 1, remaining)?;
                    validate(otherwise, depth + 1, remaining)
                }
                Step::While { test, max, body } => {
                    if !(1..=100).contains(max) || body.is_empty() {
                        return Err("require max in 1..100 and nonempty loop body".into());
                    }
                    test.validate(1)?;
                    validate(body, depth + 1, remaining)
                }
            }
        };
        check().map_err(|e| format!("step {i}: {e}"))?;
    }
    Ok(())
}

impl Program {
    pub fn parse(src: &str) -> Result<Self, String> {
        let mut doc: Document = decode(src)?;
        if doc.version != 1 {
            return Err("expected version 1".into());
        }
        let mut budget = MAX_PROGRAM_STEPS;
        validate(&doc.steps, 1, &mut budget)?;
        doc.goal.validate(1).map_err(|e| format!("goal: {e}"))?;
        doc.steps.push(Step::Assert(doc.goal));
        Ok(Self(doc.steps))
    }
}

impl Step {
    /// Parses and validates one top-level step, as streamed from a planner reply. `remaining` is the
    /// step budget shared with the other steps of the same program (256 in all, nested ones counted).
    pub fn parse_one(src: &str, remaining: &mut usize) -> Result<Self, String> {
        let step: Self = decode(src)?;
        validate(std::slice::from_ref(&step), 1, remaining)?;
        Ok(step)
    }
}

/// The step budget of one program, for [`Step::parse_one`].
pub const MAX_PROGRAM_STEPS: usize = 256;

impl Program {
    /// A program of already validated steps with no goal, run as one part of a streamed reply.
    pub(crate) fn part(steps: Vec<Step>) -> Self {
        Self(steps)
    }

    /// Every path named by a `file` predicate, so a backend knows what to stat.
    pub fn files(&self) -> Vec<String> {
        fn pred(p: &Predicate, out: &mut Vec<String>) {
            match p {
                Predicate::File(f) => out.push(f.clone()),
                Predicate::Not(p) => pred(p, out),
                Predicate::All(ps) | Predicate::Any(ps) => ps.iter().for_each(|p| pred(p, out)),
                _ => {}
            }
        }
        fn steps(s: &[Step], out: &mut Vec<String>) {
            for step in s {
                match step {
                    Step::Assert(p) | Step::WaitUntil { test: p, .. } => pred(p, out),
                    Step::If {
                        test,
                        then,
                        otherwise,
                    } => {
                        pred(test, out);
                        steps(then, out);
                        steps(otherwise, out);
                    }
                    Step::While { test, body, .. } => {
                        pred(test, out);
                        steps(body, out);
                    }
                    _ => {}
                }
            }
        }
        let mut out = Vec::new();
        steps(&self.0, &mut out);
        out.sort();
        out.dedup();
        out
    }

    pub fn steps(&self) -> &[Step] {
        &self.0
    }
}

impl Patch {
    pub fn files(&self) -> Vec<String> {
        Program(self.0.steps.clone()).files()
    }

    pub fn parse(src: &str) -> Result<Self, String> {
        let patch: Repair = decode(src)?;
        validate(&patch.steps, 1, &mut 32)?;
        if patch.replace_action && patch.steps.is_empty() {
            return Err("empty replacement".into());
        }
        Ok(Self(patch))
    }

    pub(crate) fn parts(&self) -> (u32, bool, &[Step]) {
        (self.0.failure, self.0.replace_action, &self.0.steps)
    }
}
