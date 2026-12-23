use crate::{Action, Predicate, Query};
use serde::Serialize;
use std::collections::BTreeSet;

/// State of a node whose text could not be read: its `value` is empty but not known to be.
pub const UNREADABLE: &str = "unreadable";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    /// Generation-specific, never reused for a replacement node.
    pub id: u64,
    pub role: String,
    pub name: String,
    pub value: String,
    pub states: BTreeSet<String>,
    /// Depth below the window root, for display only.
    pub depth: u16,
}

impl Node {
    pub fn new(id: u64, role: &str, name: &str) -> Self {
        Self {
            id,
            role: role.into(),
            name: name.into(),
            value: String::new(),
            states: BTreeSet::from(["enabled".into()]),
            depth: 0,
        }
    }

    /// True if every field of `q` holds for this node. Names and values are
    /// exact, except that one ending in `…` (as the view cuts long ones)
    /// matches every text starting with what comes before the `…`.
    pub fn matches(&self, q: &Query) -> bool {
        q.role.as_ref().is_none_or(|s| *s == self.role)
            && q.name
                .as_ref()
                .is_none_or(|s| same_text(&one_line(s), &one_line(&self.name)))
            && q.value.as_ref().is_none_or(|s| {
                !self.states.contains(UNREADABLE) && same_text(&readable(s), &readable(&self.value))
            })
            && q.state.as_ref().is_none_or(|s| match s.as_str() {
                // As the view shows it: a node is disabled when nothing says that it is enabled.
                "disabled" => !self.states.contains("enabled"),
                s => self.states.contains(s),
            })
            && q.name_contains.as_ref().is_none_or(|s| {
                one_line(&self.name)
                    .to_lowercase()
                    .contains(&one_line(s).to_lowercase())
            })
    }

    /// True if `q` gives this node's whole name, not the beginning of it.
    pub(crate) fn has_exact_name(&self, q: &Query) -> bool {
        q.name
            .as_ref()
            .is_some_and(|s| one_line(s) == one_line(&self.name))
    }
}

/// `s` as a reader sees it: every special space (no-break, thin, ...) is a plain one, and marks
/// that take no room are left out. The view prints this and queries match by it, because apps put
/// such characters in labels ("9:00\u{202f}AM") and no model copies them reliably.
pub fn readable(s: &str) -> String {
    s.chars()
        .filter(|c| {
            !matches!(*c, '\u{ad}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}'
                | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
        })
        .map(|c| {
            if c.is_whitespace() && !c.is_ascii() {
                ' '
            } else {
                c
            }
        })
        .collect()
}

/// [`readable`] with every run of white space, line breaks included, as one space.
fn one_line(s: &str) -> String {
    readable(s).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `wanted` equals `actual`, or is a prefix of it cut with `…` (or `...`).
fn same_text(wanted: &str, actual: &str) -> bool {
    if wanted == actual {
        return true;
    }
    let cut = wanted.strip_suffix('…').or_else(|| wanted.strip_suffix("..."));
    // A bare `…` would match everything; ask for a real prefix.
    cut.is_some_and(|p| p.chars().count() >= 8 && actual.starts_with(p))
}

/// Complete foreground snapshot unless `unavailable`. Files are independent.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Ui {
    pub window: Option<String>,
    /// The app that owns the window. A step may name the app instead of the
    /// title, because many apps change their title as the document changes.
    pub app: Option<String>,
    pub focus: Option<u64>,
    pub nodes: Vec<Node>,
    pub unavailable: bool,
    /// Some of the window could not be read (deadline, size limit, an object that gave no
    /// answer). What is in `nodes` is there; what is not may still exist.
    pub partial: bool,
    pub files: BTreeSet<String>,
    /// Recent output of the agent's terminal session, if the platform has one.
    pub terminal: Option<String>,
    /// `terminal` without the command lines the agent typed, for `output` tests: the line
    /// `make; echo DONE-1` must not count as the output `DONE-1`. `None` = same as `terminal`.
    pub terminal_output: Option<String>,
    /// Extra facts about the window from the platform, shown on the window
    /// line, e.g. a terminal's tty, foreground command and cwd, or a note
    /// that the tree was cut off at its deadline.
    pub context: Option<String>,
    /// The platform knows that the window with the keyboard is a terminal, whatever `app` says
    /// (a terminal can be started under any app id).
    pub terminal_in_front: bool,
}

impl Ui {
    /// True if `w` is the window's exact title or its app's name. A blank `w` is true
    /// when no window is in front.
    pub fn in_window(&self, w: &str) -> bool {
        if w.trim().is_empty() {
            // Blank: true when nothing is in front.
            let none = |s: Option<&str>| s.is_none_or(|s| s.trim().is_empty());
            return none(self.window.as_deref()) && none(self.app.as_deref());
        }
        let w = one_line(w);
        let same = |s: Option<&str>| s.is_some_and(|s| one_line(s).eq_ignore_ascii_case(&w));
        same(self.window.as_deref()) || same(self.app.as_deref())
    }

    /// Whether "no node matches `q`" (or the focused one does not) is proof that there is none.
    fn can_rule_out(&self, q: &Query, focus: bool) -> bool {
        let focused = self.focus.is_some_and(|id| self.nodes.iter().any(|n| n.id == id));
        if self.partial && !(focus && focused) {
            return false;
        }
        // A node that matches but for a value nobody could read.
        q.value.is_none() || {
            let rest = Query {
                value: None,
                ..q.clone()
            };
            !self.nodes.iter().any(|n| {
                n.states.contains(UNREADABLE) && (!focus || self.focus == Some(n.id)) && n.matches(&rest)
            })
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Truth {
    True,
    False,
    Unknown,
}

impl From<bool> for Truth {
    fn from(value: bool) -> Self {
        if value { Self::True } else { Self::False }
    }
}

impl Predicate {
    pub fn eval(&self, ui: &Ui) -> Truth {
        self.observe(ui, &mut |_, _| {})
    }

    /// Visit every leaf in source order so a disjunction switching witnesses
    /// cannot silently carry over a stability interval.
    pub(crate) fn observe(&self, ui: &Ui, record: &mut impl FnMut(Truth, Option<u64>)) -> Truth {
        use Truth::*;
        let (result, witness) = match self {
            Self::Not(p) => {
                return match p.observe(ui, record) {
                    True => False,
                    False => True,
                    Unknown => Unknown,
                };
            }
            Self::All(ps) | Self::Any(ps) => {
                let (identity, decisive) = if matches!(self, Self::All(_)) {
                    (True, False)
                } else {
                    (False, True)
                };
                let mut result = identity;
                for p in ps {
                    let t = p.observe(ui, record);
                    if t == decisive || (t == Unknown && result == identity) {
                        result = t;
                    }
                }
                return result;
            }
            Self::File(path) => (ui.files.contains(path).into(), None),
            Self::Output(text) => match ui.terminal_output.as_ref().or(ui.terminal.as_ref()) {
                Some(t) => (t.contains(text.as_str()).into(), None),
                None => (Truth::Unknown, None),
            },
            _ if ui.unavailable => (Unknown, None),
            Self::Window(s) => (ui.in_window(s).into(), None),
            Self::Exists(q) | Self::Focus(q) => {
                let focus = matches!(self, Self::Focus(_));
                // `nth` means the same as in a target: that match, counted in view order.
                let id = match q.nth {
                    None => ui
                        .nodes
                        .iter()
                        .find(|n| (!focus || ui.focus == Some(n.id)) && n.matches(q)),
                    Some(n) => ui
                        .nodes
                        .iter()
                        .filter(|n| n.matches(q))
                        .nth((n as usize).saturating_sub(1))
                        .filter(|n| !focus || ui.focus == Some(n.id)),
                }
                .map(|n| n.id);
                (
                    if id.is_none() && !ui.can_rule_out(q, focus) {
                        Unknown
                    } else {
                        id.is_some().into()
                    },
                    id,
                )
            }
        };
        record(result, witness);
        result
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    Act { window: String, id: u64, action: Action },
    Key { window: String, chord: String },
    Type { window: String, text: String },
    Open(String),
    Switch(String),
    Call(String),
    Shell(String),
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DispatchError {
    Stale,
    Denied,
    /// A lost acknowledgement is not proof that the action didn't happen.
    Indeterminate,
}

/// Time is monotonic integer milliseconds. Reads must be fresh even if no
/// notification arrived. Effects must recheck identity/scope before delivery.
pub trait Backend {
    fn now(&self) -> u64;
    /// Re-read live state. Called before every snapshot the runtime uses.
    /// The mock's state is already current, so the default does nothing.
    fn refresh(&mut self) {}
    fn snapshot(&self) -> &Ui;
    /// Advance to the next notification or `until`, whichever is earlier.
    /// For a future deadline, must make progress without overshooting it.
    fn advance(&mut self, until: u64);
    /// `effect` is about to be put to the user as a question, so a backend that draws the question knows
    /// which element it is about. The default does nothing.
    fn asking(&mut self, _effect: &Effect) {}
    fn dispatch(&mut self, effect: Effect) -> Result<(), DispatchError>;
}

/// Lets a session borrow a backend, so the agent loop keeps ownership across segments.
impl<B: Backend + ?Sized> Backend for &mut B {
    fn now(&self) -> u64 {
        (**self).now()
    }
    fn refresh(&mut self) {
        (**self).refresh()
    }
    fn snapshot(&self) -> &Ui {
        (**self).snapshot()
    }
    fn advance(&mut self, until: u64) {
        (**self).advance(until)
    }
    fn asking(&mut self, effect: &Effect) {
        (**self).asking(effect)
    }
    fn dispatch(&mut self, effect: Effect) -> Result<(), DispatchError> {
        (**self).dispatch(effect)
    }
}

#[cfg(test)]
mod query_tests {
    use super::*;
    use crate::Query;

    #[test]
    fn name_contains_ignores_case_and_matches_part_of_the_name() {
        let n = Node::new(1, "document", "Mechanical Keyboard for sale | eBay");
        let q: Query = serde_json::from_str(r#"{"name_contains": "keyboard"}"#).unwrap();
        assert!(n.matches(&q));
        let q: Query = serde_json::from_str(r#"{"role": "link", "name_contains": "keyboard"}"#).unwrap();
        assert!(!n.matches(&q));
        let q: Query = serde_json::from_str(r#"{"name": "keyboard"}"#).unwrap();
        assert!(!n.matches(&q), "exact name stays exact");
    }

    #[test]
    fn a_name_cut_with_an_ellipsis_matches_by_prefix() {
        let n = Node::new(
            1,
            "link",
            "Replacement keycaps for CORSAIR K70 RGB Rapidfire Mechanical Gaming Keyboard New",
        );
        for name in [
            "Replacement keycaps for CORSAIR…",
            "Replacement keycaps for CORSAIR...",
        ] {
            let q = Query {
                role: Some("link".into()),
                name: Some(name.into()),
                ..Query::default()
            };
            assert!(n.matches(&q), "{name}");
        }
        let q = Query {
            name: Some("Repl…".into()),
            ..Query::default()
        };
        assert!(!n.matches(&q), "too short a prefix");
        let q = Query {
            name: Some("keycaps…".into()),
            ..Query::default()
        };
        assert!(!n.matches(&q), "a prefix, not a substring");
    }
}
