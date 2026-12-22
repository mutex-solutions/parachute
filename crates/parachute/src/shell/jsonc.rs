//! JSON with comments, as Waybar reads it: where each value stands in the text, so that one
//! entry can be added or taken out while the user's comments and layout stay as they are.

use anyhow::{Result, bail};
use std::ops::Range;

/// A value and its place in the text.
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub span: Range<usize>,
    pub kind: Kind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Object(Vec<Entry>),
    /// The items, each with the place of the comma after it.
    List(Vec<(Node, Option<usize>)>),
    Text(String),
    /// A number, `true`, `false` or `null`.
    Other,
}

/// `"key": value` in an object.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub key: String,
    /// Where the key starts.
    pub start: usize,
    pub value: Node,
    /// The comma after it.
    pub comma: Option<usize>,
}

impl Node {
    /// The entries of an object; none for anything else.
    pub fn entries(&self) -> &[Entry] {
        match &self.kind {
            Kind::Object(e) => e,
            _ => &[],
        }
    }

    /// The items of a list; none for anything else.
    pub fn items(&self) -> &[(Node, Option<usize>)] {
        match &self.kind {
            Kind::List(i) => i,
            _ => &[],
        }
    }

    pub fn is_text(&self, text: &str) -> bool {
        matches!(&self.kind, Kind::Text(t) if t == text)
    }
}

/// Parse a whole text. Comments and a comma after the last entry are accepted.
pub fn parse(text: &str) -> Result<Node> {
    let mut p = Parser {
        text,
        at: 0,
        depth: 0,
    };
    let node = p.value()?;
    p.space()?;
    if p.at < text.len() {
        return p.fail("something after the end");
    }
    Ok(node)
}

struct Parser<'a> {
    text: &'a str,
    at: usize,
    depth: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }

    fn fail<T>(&self, what: &str) -> Result<T> {
        let before = self.text.get(..self.at).unwrap_or(self.text);
        bail!(
            "not valid JSON at line {}: {what}",
            before.matches('\n').count() + 1
        )
    }

    /// Skip spaces and comments.
    fn space(&mut self) -> Result<()> {
        loop {
            let rest = &self.text[self.at..];
            if let Some(c) = rest
                .chars()
                .next()
                .filter(|c| c.is_whitespace() || *c == '\u{feff}')
            {
                self.at += c.len_utf8();
            } else if rest.starts_with("//") {
                self.at += rest.find('\n').unwrap_or(rest.len());
            } else if rest.starts_with("/*") {
                match rest.find("*/") {
                    Some(end) => self.at += end + 2,
                    None => return self.fail("a comment without an end"),
                }
            } else {
                return Ok(());
            }
        }
    }

    fn value(&mut self) -> Result<Node> {
        self.space()?;
        let start = self.at;
        let kind = match self.peek() {
            Some(open @ (b'{' | b'[')) => {
                self.depth += 1;
                if self.depth > 100 {
                    return self.fail("nested too deep");
                }
                self.at += 1;
                let kind = if open == b'{' {
                    self.object()?
                } else {
                    self.list()?
                };
                self.depth -= 1;
                kind
            }
            Some(b'"') => Kind::Text(self.string()?),
            Some(_) => {
                let rest = &self.text[start..];
                let len = rest
                    .find(|c: char| !c.is_ascii_alphanumeric() && !"+-.".contains(c))
                    .unwrap_or(rest.len());
                if serde_json::from_str::<serde_json::Value>(&rest[..len]).is_err() {
                    return self.fail("expected a value");
                }
                self.at += len;
                Kind::Other
            }
            None => return self.fail("the text ends too early"),
        };
        Ok(Node {
            span: start..self.at,
            kind,
        })
    }

    fn string(&mut self) -> Result<String> {
        let start = self.at;
        let mut escaped = false;
        for (i, b) in self.text.as_bytes()[start..].iter().enumerate().skip(1) {
            match b {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'"' => {
                    let raw = &self.text[start..=start + i];
                    let Ok(s) = serde_json::from_str(raw) else {
                        return self.fail("a string that is not valid");
                    };
                    self.at = start + i + 1;
                    return Ok(s);
                }
                _ => {}
            }
        }
        self.fail("a string without an end")
    }

    /// The comma after an entry, or `None` at the closing bracket.
    fn comma(&mut self, close: u8) -> Result<Option<usize>> {
        self.space()?;
        match self.peek() {
            Some(b',') => {
                self.at += 1;
                Ok(Some(self.at - 1))
            }
            Some(c) if c == close => Ok(None),
            _ => self.fail("expected a comma"),
        }
    }

    fn object(&mut self) -> Result<Kind> {
        let mut entries = Vec::new();
        loop {
            self.space()?;
            if self.peek() == Some(b'}') {
                self.at += 1;
                return Ok(Kind::Object(entries));
            }
            let start = self.at;
            if self.peek() != Some(b'"') {
                return self.fail("expected a name in quotes");
            }
            let key = self.string()?;
            self.space()?;
            if self.peek() != Some(b':') {
                return self.fail("expected a colon");
            }
            self.at += 1;
            let value = self.value()?;
            let comma = self.comma(b'}')?;
            entries.push(Entry {
                key,
                start,
                value,
                comma,
            });
        }
    }

    fn list(&mut self) -> Result<Kind> {
        let mut items = Vec::new();
        loop {
            self.space()?;
            if self.peek() == Some(b']') {
                self.at += 1;
                return Ok(Kind::List(items));
            }
            let item = self.value()?;
            let comma = self.comma(b']')?;
            items.push((item, comma));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_values_between_comments() {
        let text = "// \"a\": 0\n{ \"a\" /* : 9 */ : [1, \"x // y\", ], // {\n \"b\": {\"c\": \"}\"} }\n";
        let n = parse(text).unwrap();
        let e = n.entries();
        assert_eq!((e[0].key.as_str(), e[1].key.as_str()), ("a", "b"));
        assert!(e[0].value.items()[1].0.is_text("x // y"));
        assert_eq!(&text[e[1].value.span.clone()], "{\"c\": \"}\"}");
        assert_eq!(text.as_bytes()[e[0].comma.unwrap()], b',');
        assert_eq!(e[1].comma, None);
    }

    #[test]
    fn broken_text_is_an_error() {
        for t in [
            "",
            "{",
            "{\"a\" 1}",
            "{\"a\": }",
            "[1 2]",
            "{} x",
            "\"open",
            "/* open",
            "{\"a\": 1 \"b\": 2}",
        ] {
            assert!(parse(t).is_err(), "{t:?}");
        }
        assert!(parse(&"[".repeat(5000)).is_err());
    }
}
