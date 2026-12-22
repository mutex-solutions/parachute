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
        let value = value.trim();
        let value = if let Some(q) = value.strip_prefix('"') {
            q.split('"').next().unwrap_or("")
        } else if let Some(q) = value.strip_prefix('\'') {
            q.split('\'').next().unwrap_or("")
        } else {
            value.split(" #").next().unwrap_or("").trim()
        };
        if !value.is_empty() {
            out.insert(name.to_string(), value.to_string());
        }
    }
    out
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
    }
}
