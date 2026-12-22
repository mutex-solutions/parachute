//! `~/.config/parachute/env`: the settings file the installer creates.
//!
//! `parachute` reads it at start, so keys and model settings work from a key
//! binding or a fresh shell without exporting anything. A variable that is
//! already in the environment wins over the file. The file holds plain
//! `NAME=value` lines (optionally `export NAME=value`, quotes allowed), so a
//! shell can source it too. `PARACHUTE_ENV_FILE` names another file; an empty
//! value turns the file off.

use std::ffi::OsString;
use std::path::PathBuf;

/// Set in the re-executed process so the file is applied once.
const LOADED: &str = "PARACHUTE_ENV_LOADED";

/// The `NAME=value` pairs of an env file. Comments, blank lines and lines that
/// are not plain assignments are skipped; so are empty values.
pub fn parse(text: &str) -> Vec<(String, String)> {
    text.lines().filter_map(parse_line).collect()
}

fn parse_line(line: &str) -> Option<(String, String)> {
    let line = line.trim();
    let line = line.strip_prefix("export ").map_or(line, str::trim_start);
    if line.starts_with('#') {
        return None;
    }
    let (name, raw) = line.split_once('=')?;
    let valid = !name.is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !valid {
        return None;
    }
    let value = unquote(raw)?;
    (!value.is_empty()).then(|| (name.to_string(), value))
}

/// A shell-style value: 'literal', "with \" escapes", or bare up to a ` #` comment.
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
        return None; // no closing quote
    }
    let bare = match raw.find(" #") {
        Some(i) => &raw[..i],
        None => raw,
    };
    Some(bare.trim().to_string())
}

/// Where the settings file is: `PARACHUTE_ENV_FILE`, else
/// `$XDG_CONFIG_HOME/parachute/env`, else `~/.config/parachute/env`.
/// `None` when it is turned off or there is no home directory.
pub fn path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("PARACHUTE_ENV_FILE") {
        return (!p.is_empty()).then(|| PathBuf::from(p));
    }
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(config.join("parachute/env"))
}

/// The pairs of `file` whose names are not in the environment yet.
fn missing(file: Vec<(String, String)>, is_set: impl Fn(&str) -> bool) -> Vec<(String, String)> {
    file.into_iter().filter(|(name, _)| !is_set(name)).collect()
}

/// Apply the settings file to this process. Changing the environment of a
/// running process is not safe in Rust, so when the file adds anything the
/// program starts itself again with the additions (same process id, same
/// arguments, same standard streams). Any error leaves the environment as it is.
pub fn load() {
    if std::env::var_os(LOADED).is_some() {
        return;
    }
    let Some(text) = path().and_then(|p| std::fs::read_to_string(p).ok()) else {
        return;
    };
    let add = missing(parse(&text), |name| std::env::var_os(name).is_some());
    if add.is_empty() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let count = add.len().to_string();
    use std::os::unix::process::CommandExt;
    // `exec` only returns when it failed; then we go on without the file.
    let _ = std::process::Command::new(exe)
        .args(args)
        .envs(add)
        .env(LOADED, count)
        .exec();
}

/// How many variables [`load`] took from the file, for `parachute doctor`.
pub fn loaded_count() -> Option<usize> {
    std::env::var(LOADED).ok()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_assignments_are_read() {
        let text = "# model\nPARACHUTE_API=openai\nexport PARACHUTE_MODEL=\"gpt x\"\n\
                    KEY='a b#c'  \nURL=http://h:1/v1 # the gateway\n  EMPTY=\n#OFF=1\n";
        assert_eq!(
            parse(text),
            vec![
                ("PARACHUTE_API".to_string(), "openai".to_string()),
                ("PARACHUTE_MODEL".to_string(), "gpt x".to_string()),
                ("KEY".to_string(), "a b#c".to_string()),
                ("URL".to_string(), "http://h:1/v1".to_string()),
            ]
        );
    }

    #[test]
    fn other_shell_lines_are_skipped() {
        assert!(parse("set -a\n. other\n1BAD=x\nA-B=x\nNAME\nQ=\"open\nif true; then\n").is_empty());
        assert_eq!(
            parse(r#"A="say \"hi\" \\ there""#),
            vec![("A".into(), r#"say "hi" \ there"#.into())]
        );
        assert_eq!(parse("A=x#y"), vec![("A".into(), "x#y".into())]);
    }

    #[test]
    fn the_environment_wins_over_the_file() {
        let file = parse("A=1\nB=2\nC=3\n");
        let add = missing(file, |n| n == "B");
        assert_eq!(add, vec![("A".into(), "1".into()), ("C".into(), "3".into())]);
    }
}
