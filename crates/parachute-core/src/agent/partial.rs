//! Finds the complete steps of a planner reply while it is still streaming.
//!
//! The reply is one JSON object `{"note": ..., "program": {"version": 1, "steps": [...], "goal": ...}, ...}`.
//! [`StepStream`] scans the text as it arrives, tracks strings, escapes and nesting, and hands out the
//! source text of each element of `program.steps` once its closing brace has arrived. An element that is
//! still open (for example cut off by the token limit) is never handed out. Text before the first `{`
//! (prose, a code fence) is skipped, also when the prose has braces of its own ("the {role} query"),
//! and scanning stops when the outer object closes.
//!
//! What has arrived may already show that the reply is not a program to run: a `fail` or `done` text,
//! another `version`, or something in `steps` that is no object. From there on nothing is handed out
//! ("held"), and the loop judges the reply as a whole when it is complete.

#[derive(Debug)]
enum Frame {
    /// An object; `key` is the last key read, `want_key` whether the next string is a key.
    Object {
        key: String,
        want_key: bool,
    },
    Array,
}

/// Incremental scanner over one reply. Feed it text with [`StepStream::push`].
#[derive(Debug, Default)]
pub struct StepStream {
    text: String,
    /// Byte offset of the next character to scan.
    pos: usize,
    stack: Vec<Frame>,
    in_string: bool,
    escaped: bool,
    /// Where the string being read started (after its quote).
    string_start: usize,
    /// Where the step being read started (its `{`).
    step_start: Option<usize>,
    finished: bool,
    /// Where the outer object started, until its first key shows that it is one.
    root_start: Option<usize>,
    /// No further step is handed out; see the module docs.
    held: bool,
    /// A step has closed and the comma after it has not come yet.
    after_step: bool,
    /// A `steps` array was read already.
    steps_seen: bool,
    /// Where the value of `program.version` started.
    version_start: Option<usize>,
}

impl StepStream {
    pub fn new() -> Self {
        Self::default()
    }

    /// The whole reply text received so far.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Appends `chunk` and returns the source of every step that is now complete, in order.
    pub fn push(&mut self, chunk: &str) -> Vec<String> {
        self.text.push_str(chunk);
        let mut out = Vec::new();
        while !self.finished && self.pos < self.text.len() {
            let i = self.pos;
            let c = self.text.as_bytes()[i];
            self.pos += 1;
            if self.in_string {
                if self.escaped {
                    self.escaped = false;
                } else if c == b'\\' {
                    self.escaped = true;
                } else if c == b'"' {
                    self.in_string = false;
                    self.end_string(i);
                }
                continue;
            }
            if self.stack.is_empty() && c != b'{' {
                continue; // before the outer object
            }
            if !self.root_holds(c) || c.is_ascii_whitespace() {
                continue;
            }
            self.check_step_separator(c);
            match c {
                b'"' => {
                    self.in_string = true;
                    self.string_start = i + 1;
                }
                b'{' => {
                    if self.stack.is_empty() {
                        self.root_start = Some(i);
                    }
                    if self.at_steps_element() {
                        self.step_start = Some(i);
                    }
                    self.stack.push(Frame::Object {
                        key: String::new(),
                        want_key: true,
                    });
                }
                b'[' => {
                    self.stack.push(Frame::Array);
                    if self.at_steps_element() {
                        self.held |= std::mem::replace(&mut self.steps_seen, true);
                    }
                }
                b'}' | b']' => {
                    self.stack.pop();
                    if c == b'}'
                        && self.at_steps_element()
                        && let Some(start) = self.step_start.take()
                    {
                        self.after_step = true;
                        if !self.held {
                            out.push(self.text[start..=i].to_string());
                        }
                    }
                    if self.stack.is_empty() {
                        self.finished = true;
                    }
                }
                b':' => {
                    if self.at_version() {
                        self.version_start = Some(i + 1);
                    }
                    if let Some(Frame::Object { want_key, .. }) = self.stack.last_mut() {
                        *want_key = false;
                    }
                }
                b',' => {
                    if self.at_version()
                        && let Some(start) = self.version_start.take()
                    {
                        self.held |= self.text[start..i].trim() != "1";
                    }
                    if let Some(Frame::Object { want_key, .. }) = self.stack.last_mut() {
                        *want_key = true;
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// False when the outer `{` turns out to be prose: then scanning starts again after it.
    /// An object starts with a quoted key and a colon. Called with every character outside strings.
    fn root_holds(&mut self, c: u8) -> bool {
        let Some(start) = self.root_start else { return true };
        let key_read = self.string_start > start;
        match c {
            _ if c.is_ascii_whitespace() => true,
            b'"' if !key_read => true,
            b':' if key_read => {
                self.root_start = None;
                true
            }
            _ => {
                self.stack.clear();
                self.root_start = None;
                self.pos = start + 1;
                false
            }
        }
    }

    /// Holds everything back when `c` cannot follow in a list of step objects.
    fn check_step_separator(&mut self, c: u8) {
        if !self.at_steps_element() {
            return;
        }
        let fits = match c {
            b'{' => !self.after_step,
            b',' => self.after_step,
            b']' => true,
            _ => false,
        };
        self.after_step = false;
        self.held |= !fits;
    }

    /// True right inside the "program" object, at its "version" field.
    fn at_version(&self) -> bool {
        matches!(
            self.stack.as_slice(),
            [Frame::Object { key: k1, .. }, Frame::Object { key: k2, .. }] if k1 == "program" && k2 == "version"
        )
    }

    fn end_string(&mut self, end: usize) {
        // An answer or a refusal: whatever program follows in the same reply is not to run.
        if let [Frame::Object { key, want_key: false }] = self.stack.as_slice() {
            self.held |= key == "done" || key == "fail";
        }
        let raw = &self.text[self.string_start..end];
        if let Some(Frame::Object { key, want_key: true }) = self.stack.last_mut() {
            // Keys we care about have no escapes; decode anyway so "st\u0065ps" is not missed.
            *key = serde_json::from_str::<String>(&format!("\"{raw}\"")).unwrap_or_else(|_| raw.to_string());
        }
    }

    /// True when the stack is exactly root object → "program" object → "steps" array,
    /// i.e. the next value opened is a top-level step.
    fn at_steps_element(&self) -> bool {
        matches!(
            self.stack.as_slice(),
            [Frame::Object { key: k1, .. }, Frame::Object { key: k2, .. }, Frame::Array]
                if k1 == "program" && k2 == "steps"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPLY: &str = r#"Here you go:
```json
{"note":"a } tricky \" note [","program":{"version":1,"steps":[{"open":"Settings"},{"wait_until":{"test":{"exists":{"name":"Display"}},"timeout_ms":3000}},{"if":{"test":{"exists":{"name":"x"}},"then":[{"key":{"window":"w","chord":"Enter"}}]}}],"goal":{"exists":{"name":"Display"}}},"finishes_task":false}
```"#;

    fn steps_in_chunks(size: usize) -> Vec<String> {
        let mut s = StepStream::new();
        let chars: Vec<char> = REPLY.chars().collect();
        let mut out = Vec::new();
        for chunk in chars.chunks(size) {
            out.extend(s.push(&chunk.iter().collect::<String>()));
        }
        assert_eq!(s.text(), REPLY);
        out
    }

    #[test]
    fn finds_each_top_level_step_whatever_the_chunking() {
        for size in [1, 2, 3, 7, 50, 10_000] {
            let steps = steps_in_chunks(size);
            assert_eq!(steps.len(), 3, "chunk size {size}");
            assert_eq!(steps[0], r#"{"open":"Settings"}"#);
            assert!(steps[1].starts_with(r#"{"wait_until""#));
            assert!(steps[2].starts_with(r#"{"if""#) && steps[2].ends_with("}}]}}"));
        }
    }

    #[test]
    fn a_step_appears_only_when_its_brace_closes() {
        let mut s = StepStream::new();
        assert!(
            s.push(r#"{"note":"x","program":{"version":1,"steps":[{"open":"Sett"#)
                .is_empty()
        );
        assert!(s.push(r#"ings""#).is_empty());
        assert_eq!(s.push(r#"},{"key":{"#), vec![r#"{"open":"Settings"}"#]);
        // Cut off here (token limit): the open step is never handed out.
        assert!(s.push(r#""window":"w""#).is_empty());
    }

    #[test]
    fn ignores_steps_outside_program_and_done_replies() {
        let mut s = StepStream::new();
        assert!(s.push(r#"{"steps":[{"open":"x"}],"done":"all good"}"#).is_empty());
        let mut s = StepStream::new();
        assert!(
            s.push(r#"{"program":{"goal":{"all":[{"open":"x"}]}}}"#)
                .is_empty()
        );
        // Nothing after the outer object is scanned.
        let mut s = StepStream::new();
        assert!(
            s.push(r#"{"done":"x"} {"program":{"steps":[{"open":"y"}]}}"#)
                .is_empty()
        );
    }
}
