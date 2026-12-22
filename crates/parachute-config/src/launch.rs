//! Launch overrides: `~/.config/parachute/launch.json`, the command Parachute runs to open
//! an app instead of its desktop entry.
//!
//! ```json
//! { "chromium": ["chromium", "--user-data-dir=/home/me/.config/chromium-work"] }
//! ```
//!
//! A key matches a desktop entry id or an app name, case ignored. The value is the command
//! and its arguments. `parachute-linux` reads the file when it opens an app.

use crate::store::Paths;
use anyhow::{Context, Result};
use std::collections::BTreeMap;

/// App name or desktop id → command line.
pub type Overrides = BTreeMap<String, Vec<String>>;

/// Read the overrides. A missing file is no overrides.
pub fn load(paths: &Paths) -> Result<Overrides> {
    match std::fs::read_to_string(&paths.launch) {
        Ok(text) if text.trim().is_empty() => Ok(Overrides::new()),
        Ok(text) => serde_json::from_str(&text).with_context(|| {
            format!(
                "{} must be a JSON object of name: [command, args...]",
                paths.launch.display()
            )
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Overrides::new()),
        Err(e) => Err(e).with_context(|| format!("cannot read {}", paths.launch.display())),
    }
}

/// Write the overrides (entries with an empty command are dropped).
pub fn save(paths: &Paths, overrides: &Overrides) -> Result<()> {
    let kept: Overrides = overrides
        .iter()
        .filter(|(k, v)| !k.trim().is_empty() && v.first().is_some_and(|c| !c.trim().is_empty()))
        .map(|(k, v)| (k.trim().to_string(), v.clone()))
        .collect();
    std::fs::create_dir_all(&paths.dir)?;
    let text = serde_json::to_string_pretty(&kept)? + "\n";
    std::fs::write(&paths.launch, text).with_context(|| format!("cannot write {}", paths.launch.display()))
}

/// Split a command line into words: spaces separate, single and double quotes group.
pub fn split_command(line: &str) -> Vec<String> {
    let (mut out, mut cur, mut quote, mut any) = (Vec::new(), String::new(), None::<char>, false);
    for c in line.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => cur.push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                any = true;
            }
            None if c.is_whitespace() => {
                if any || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            None => cur.push(c),
        }
    }
    if any || !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// The opposite of [`split_command`], for showing a command in one text field.
pub fn join_command(words: &[String]) -> String {
    words
        .iter()
        .map(|w| {
            if !w.is_empty() && !w.contains(|c: char| c.is_whitespace() || c == '"' || c == '\'') {
                w.clone()
            } else if !w.contains('"') {
                format!("\"{w}\"")
            } else {
                // Double quotes go into single ones, and single quotes into double ones.
                format!("'{}'", w.replace('\'', "'\"'\"'"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_and_joins() {
        let words = split_command("chromium --user-data-dir=\"/home/me/my profile\" 'a b' c");
        assert_eq!(
            words,
            ["chromium", "--user-data-dir=/home/me/my profile", "a b", "c"]
        );
        assert_eq!(split_command(&join_command(&words)), words);
        assert!(split_command("   ").is_empty());
        for words in [
            &["player", "Sam's", "--paused"][..],
            &["sh", "-c", "echo \"hi there\"", ""],
            &["a", "both \" and '", "'", "\"", "tab\there"],
        ] {
            let words: Vec<String> = words.iter().map(|w| (*w).to_string()).collect();
            assert_eq!(split_command(&join_command(&words)), words);
        }
    }
}
