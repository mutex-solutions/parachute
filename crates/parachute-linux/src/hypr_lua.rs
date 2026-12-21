// SPDX-License-Identifier: MIT
// Ported to Rust from IlyasKhallouki/hypruse 78ba47a, src/hypruse/hyprctl.py
// (parse_provider, lua_str, the _lua_* builders), Copyright (c) 2026 Ilyas Khallouki.
// See NOTICE at the repository root.

//! Hyprland dispatchers as typed values, rendered for whichever config
//! manager the session runs.
//!
//! Hyprland 0.56 added a Lua config manager beside hyprlang. Under Lua,
//! `dispatch X` is evaluated as `hl.dispatch(X)` with the Lua standard
//! library open, so every legacy dispatcher string is a syntax error, and an
//! unescaped argument is code running inside the compositor. Every argument
//! therefore goes through [`lua_str`] or is an integer; nothing is spliced in
//! raw.
use anyhow::{Result, bail};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    Lua,
    Hyprlang,
}

/// Read the config manager out of a `j/status` reply. Anything unreadable
/// means hyprlang: before 0.56 `status` does not exist, and that is exactly
/// the session that wants legacy strings.
pub fn parse_provider(reply: &str) -> Provider {
    match serde_json::from_str::<serde_json::Value>(reply.trim()) {
        Ok(v) if v["configProvider"] == "lua" => Provider::Lua,
        _ => Provider::Hyprlang,
    }
}

/// `text` as a Lua string literal, byte for byte.
///
/// Every byte outside printable ASCII, and `"`, `\` and `;`, becomes a
/// three-digit decimal escape. Three digits always, because Lua reads up to
/// three and a short escape followed by a digit would become another byte.
/// `;` is escaped (hypruse does not) so a literal can never end a command
/// inside a `[[BATCH]]` request. Long-bracket literals are never used: they
/// swallow a leading newline, rewrite CRLF and end early on `]]`.
pub fn lua_str(text: &str) -> Result<String> {
    if text.contains('\0') {
        bail!("a NUL byte cannot be sent to Hyprland");
    }
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for b in text.bytes() {
        if (0x20..0x7f).contains(&b) && !matches!(b, b'"' | b'\\' | b';') {
            out.push(b as char);
        } else {
            out.push_str(&format!("\\{b:03}"));
        }
    }
    out.push('"');
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyState {
    Down,
    Up,
}

impl KeyState {
    fn word(self) -> &'static str {
        match self {
            KeyState::Down => "down",
            KeyState::Up => "up",
        }
    }
}

/// The dispatchers Parachute may send. Window selectors are Hyprland's
/// (`address:0x…`, `class:…`, `pid:…`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dispatch {
    Focus(String),
    /// A command line run by the compositor (through its shell), with an
    /// optional rule prefix such as `workspace 3 silent`.
    Exec {
        cmd: String,
        rule: Option<String>,
    },
    Workspace(String),
    Close(String),
    MoveCursor(i32, i32),
    SendShortcut {
        mods: String,
        key: String,
        window: Option<String>,
    },
    SendKeyState {
        mods: String,
        key: String,
        state: KeyState,
        window: String,
    },
}

impl Dispatch {
    /// A short name for logs.
    pub fn name(&self) -> &'static str {
        match self {
            Dispatch::Focus(_) => "focuswindow",
            Dispatch::Exec { .. } => "exec",
            Dispatch::Workspace(_) => "workspace",
            Dispatch::Close(_) => "closewindow",
            Dispatch::MoveCursor(..) => "movecursor",
            Dispatch::SendShortcut { .. } => "sendshortcut",
            Dispatch::SendKeyState { .. } => "sendkeystate",
        }
    }

    fn exec_line(cmd: &str, rule: &Option<String>) -> String {
        match rule {
            Some(r) => format!("[{r}] {cmd}"),
            None => cmd.to_string(),
        }
    }

    /// The Lua expression (the argument of `dispatch`).
    pub fn lua(&self) -> Result<String> {
        let win = |w: &Option<String>| -> Result<String> {
            Ok(match w {
                Some(w) => format!(", window = {}", lua_str(w)?),
                None => String::new(),
            })
        };
        Ok(match self {
            Dispatch::Focus(w) => format!("hl.dsp.focus({{ window = {} }})", lua_str(w)?),
            // exec_cmd, not exec_raw: only exec_cmd parses a `[rule]` prefix.
            Dispatch::Exec { cmd, rule } => {
                format!("hl.dsp.exec_cmd({})", lua_str(&Self::exec_line(cmd, rule))?)
            }
            // Switching the workspace you look at is hl.dsp.focus, not hl.dsp.workspace.
            Dispatch::Workspace(ws) => format!("hl.dsp.focus({{ workspace = {} }})", lua_str(ws)?),
            Dispatch::Close(w) => format!("hl.dsp.window.close({{ window = {} }})", lua_str(w)?),
            Dispatch::MoveCursor(x, y) => format!("hl.dsp.cursor.move({{ x = {x}, y = {y} }})"),
            Dispatch::SendShortcut { mods, key, window } => format!(
                "hl.dsp.send_shortcut({{ mods = {}, key = {}{} }})",
                lua_str(mods)?,
                lua_str(key)?,
                win(window)?
            ),
            Dispatch::SendKeyState {
                mods,
                key,
                state,
                window,
            } => format!(
                "hl.dsp.send_key_state({{ mods = {}, key = {}, state = \"{}\", window = {} }})",
                lua_str(mods)?,
                lua_str(key)?,
                state.word(),
                lua_str(window)?
            ),
        })
    }

    /// The legacy hyprlang form (`name args`). Legacy arguments are plain
    /// text split on commas and spaces, so anything that could start another
    /// command or field is refused rather than escaped.
    pub fn legacy(&self) -> Result<String> {
        fn plain(s: &str, field: bool) -> Result<&str> {
            if s.chars()
                .any(|c| c.is_control() || c == ';' || (field && c == ','))
            {
                bail!("argument {s:?} cannot be sent as a legacy dispatcher");
            }
            Ok(s)
        }
        Ok(match self {
            Dispatch::Focus(w) => format!("focuswindow {}", plain(w, true)?),
            Dispatch::Exec { cmd, rule } => format!("exec {}", plain(&Self::exec_line(cmd, rule), false)?),
            Dispatch::Workspace(ws) => format!("workspace {}", plain(ws, true)?),
            Dispatch::Close(w) => format!("closewindow {}", plain(w, true)?),
            Dispatch::MoveCursor(x, y) => format!("movecursor {x} {y}"),
            Dispatch::SendShortcut { mods, key, window } => format!(
                "sendshortcut {}, {}, {}",
                plain(mods, true)?,
                plain(key, true)?,
                plain(window.as_deref().unwrap_or(""), true)?
            ),
            Dispatch::SendKeyState {
                mods,
                key,
                state,
                window,
            } => format!(
                "sendkeystate {}, {}, {}, {}",
                plain(mods, true)?,
                plain(key, true)?,
                state.word(),
                plain(window, true)?
            ),
        })
    }

    /// The text after `dispatch ` for this provider.
    pub fn render(&self, p: Provider) -> Result<String> {
        match p {
            Provider::Lua => self.lua(),
            Provider::Hyprlang => self.legacy(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lua_str_escapes_quotes_backslashes_and_control_bytes() {
        assert_eq!(lua_str("abc").unwrap(), "\"abc\"");
        assert_eq!(lua_str("a\"b").unwrap(), "\"a\\034b\"");
        assert_eq!(lua_str("a\\b").unwrap(), "\"a\\092b\"");
        assert_eq!(lua_str("a\nb").unwrap(), "\"a\\010b\"");
        assert_eq!(lua_str("a;b").unwrap(), "\"a\\059b\"");
    }

    #[test]
    fn lua_str_uses_three_digit_escapes_before_digits() {
        // "\t1" must not become "\91" (byte 91, '[').
        assert_eq!(lua_str("\t1").unwrap(), "\"\\0091\"");
    }

    #[test]
    fn lua_str_escapes_utf8_bytes_and_refuses_nul() {
        assert_eq!(lua_str("é").unwrap(), "\"\\195\\169\"");
        assert!(lua_str("a\0b").is_err());
    }

    #[test]
    fn lua_str_cannot_be_broken_out_of() {
        let evil = "\") os.execute(\"rm -rf ~\") --";
        let s = lua_str(evil).unwrap();
        assert!(s.starts_with('"') && s.ends_with('"'));
        assert!(!s[1..s.len() - 1].contains('"'));
        let long = "]] os.exit() [[";
        assert_eq!(lua_str(long).unwrap(), "\"]] os.exit() [[\"");
    }

    #[test]
    fn builds_lua_dispatchers() {
        assert_eq!(
            Dispatch::Focus("address:0x1234abcd".into()).lua().unwrap(),
            "hl.dsp.focus({ window = \"address:0x1234abcd\" })"
        );
        assert_eq!(
            Dispatch::Exec {
                cmd: "foot".into(),
                rule: Some("workspace 3 silent".into())
            }
            .lua()
            .unwrap(),
            "hl.dsp.exec_cmd(\"[workspace 3 silent] foot\")"
        );
        assert_eq!(
            Dispatch::MoveCursor(10, -5).lua().unwrap(),
            "hl.dsp.cursor.move({ x = 10, y = -5 })"
        );
        assert_eq!(
            Dispatch::SendKeyState {
                mods: "".into(),
                key: "b".into(),
                state: KeyState::Up,
                window: "address:0x42".into()
            }
            .lua()
            .unwrap(),
            "hl.dsp.send_key_state({ mods = \"\", key = \"b\", state = \"up\", window = \"address:0x42\" })"
        );
        assert_eq!(
            Dispatch::SendShortcut {
                mods: "CTRL".into(),
                key: "l".into(),
                window: None
            }
            .lua()
            .unwrap(),
            "hl.dsp.send_shortcut({ mods = \"CTRL\", key = \"l\" })"
        );
    }

    #[test]
    fn legacy_refuses_separators() {
        assert_eq!(
            Dispatch::Focus("address:0x1".into()).legacy().unwrap(),
            "focuswindow address:0x1"
        );
        assert!(Dispatch::Focus("a;b".into()).legacy().is_err());
        assert!(Dispatch::Focus("a,b".into()).legacy().is_err());
        assert!(
            Dispatch::Exec {
                cmd: "a\nb".into(),
                rule: None
            }
            .legacy()
            .is_err()
        );
        assert_eq!(
            Dispatch::Exec {
                cmd: "foo a,b".into(),
                rule: None
            }
            .legacy()
            .unwrap(),
            "exec foo a,b"
        );
    }

    #[test]
    fn parses_the_provider() {
        assert_eq!(
            parse_provider("\n{\"configProvider\": \"lua\", \"backend\": \"drm\"}\n"),
            Provider::Lua
        );
        assert_eq!(
            parse_provider("{\"configProvider\": \"hyprlang\"}"),
            Provider::Hyprlang
        );
        assert_eq!(parse_provider("unknown request"), Provider::Hyprlang);
    }
}
