//! Key combinations as people read them: `SUPER + ALT + ESCAPE` is Super, Alt, Esc.

/// The keys of a combination in Hyprland's syntax, one readable name each.
pub fn caps(keys: &str) -> Vec<String> {
    keys.split(['+', ','])
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .map(|k| {
            let lower = k.to_lowercase();
            match lower.as_str() {
                "escape" => "Esc".to_string(),
                "return" | "enter" => "Enter".to_string(),
                "control" => "Ctrl".to_string(),
                _ if k.chars().count() > 1 => {
                    let mut c = lower.chars();
                    c.next()
                        .map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
                }
                _ => k.to_uppercase(),
            }
        })
        .collect()
}

/// The combination on one line: `Super + Alt + P`. Empty when there is no key.
pub fn pretty(keys: &str) -> String {
    caps(keys).join(" + ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combinations_read_like_a_keyboard() {
        assert_eq!(pretty("SUPER + ALT + P"), "Super + Alt + P");
        assert_eq!(pretty("SUPER+CONTROL, ESCAPE"), "Super + Ctrl + Esc");
        assert_eq!(caps("RETURN"), ["Enter"]);
        assert!(caps("  ").is_empty());
    }
}
