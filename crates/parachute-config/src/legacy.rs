//! The older setup kept settings in `~/.config/parachute/env`, a file of `KEY=value` lines
//! that a wrapper script sourced. Parachute still reads it (lowest precedence) so nothing
//! breaks, and `parachute config migrate` moves it into `config.toml` and `secrets.toml`.

use std::collections::BTreeMap;

/// Parse `KEY=value` lines: `export` prefixes, quotes and `#` comments are handled; shell
/// expansion is not (a value with `$` is taken as written).
pub fn parse(text: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        let line = line.strip_prefix("export ").unwrap_or(line).trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((name, value)) = line.split_once('=') else {
            continue;
        };
        let name = name.trim();
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            continue;
        }
        if let Some(value) = unquote(value).filter(|v| !v.is_empty()) {
            out.insert(name.to_string(), value);
        }
    }
    out
}

/// A shell-style value: 'literal', "with \" escapes", or bare up to a ` #` comment.
/// `None` without a closing quote.
fn unquote(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if let Some(rest) = raw.strip_prefix('\'') {
        return rest.split_once('\'').map(|(v, _)| v.to_string());
    }
    if let Some(rest) = raw.strip_prefix('"') {
        let mut out = String::new();
        let mut chars = rest.chars();
        while let Some(c) = chars.next() {
            match c {
                '"' => return Some(out),
                '\\' => out.push(chars.next()?),
                c => out.push(c),
            }
        }
        return None;
    }
    raw.split(" #").next().map(|v| v.trim().to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn parses_shell_style_lines() {
        let m = super::parse("A=1\nexport B=\"two words\" # c\nC='x' \n# D=4\nE=5 # five\nbad line\n=x\n");
        assert_eq!(m.get("A").map(String::as_str), Some("1"));
        assert_eq!(m.get("B").map(String::as_str), Some("two words"));
        assert_eq!(m.get("C").map(String::as_str), Some("x"));
        assert_eq!(m.get("E").map(String::as_str), Some("5"));
        assert_eq!(m.len(), 4);
        let m = super::parse("A=\"say \\\"hi\\\" \\\\ there\"\nB=x#y\nC=\"open\nD='a b#c'  \n");
        assert_eq!(m.get("A").map(String::as_str), Some(r#"say "hi" \ there"#));
        assert_eq!(m.get("B").map(String::as_str), Some("x#y"));
        assert_eq!(m.get("C"), None);
        assert_eq!(m.get("D").map(String::as_str), Some("a b#c"));
    }
}
