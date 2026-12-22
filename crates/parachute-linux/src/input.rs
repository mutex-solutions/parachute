//! Keyboard input through a persistent uinput device. Works on any Linux
//! desktop (GNOME, KDE, Hyprland, X11). Needs write access to /dev/uinput:
//! see `parachute doctor`. Assumes a US layout for typed text; [`crate::vkbd`] types the rest.
use anyhow::{Context, Result, anyhow, bail};
use evdev::uinput::VirtualDevice;
use evdev::{AttributeSet, EventType, InputEvent, KeyCode};
use std::{thread::sleep, time::Duration};

pub struct Keyboard {
    dev: VirtualDevice,
}

/// The error when the user's Stop ended the typing.
pub const STOPPED: &str = "stopped by the user; only a part was typed";

const GAP: Duration = Duration::from_millis(4);

pub fn named(key: &str) -> Option<KeyCode> {
    use KeyCode as K;
    let k = key.to_ascii_lowercase();
    Some(match k.as_str() {
        "ctrl" | "control" => K::KEY_LEFTCTRL,
        "shift" => K::KEY_LEFTSHIFT,
        "alt" => K::KEY_LEFTALT,
        "super" | "meta" | "win" | "cmd" => K::KEY_LEFTMETA,
        "enter" | "return" => K::KEY_ENTER,
        "esc" | "escape" => K::KEY_ESC,
        "tab" => K::KEY_TAB,
        "space" => K::KEY_SPACE,
        "backspace" => K::KEY_BACKSPACE,
        "delete" | "del" => K::KEY_DELETE,
        "insert" => K::KEY_INSERT,
        "home" => K::KEY_HOME,
        "end" => K::KEY_END,
        "pageup" | "page_up" => K::KEY_PAGEUP,
        "pagedown" | "page_down" => K::KEY_PAGEDOWN,
        "up" => K::KEY_UP,
        "down" => K::KEY_DOWN,
        "left" => K::KEY_LEFT,
        "right" => K::KEY_RIGHT,
        "menu" => K::KEY_COMPOSE,
        "print" => K::KEY_SYSRQ,
        "f1" => K::KEY_F1,
        "f2" => K::KEY_F2,
        "f3" => K::KEY_F3,
        "f4" => K::KEY_F4,
        "f5" => K::KEY_F5,
        "f6" => K::KEY_F6,
        "f7" => K::KEY_F7,
        "f8" => K::KEY_F8,
        "f9" => K::KEY_F9,
        "f10" => K::KEY_F10,
        "f11" => K::KEY_F11,
        "f12" => K::KEY_F12,
        _ => return None,
    })
}

/// (key, needs shift) for one character on a US layout.
pub fn char_key(c: char) -> Option<(KeyCode, bool)> {
    use KeyCode as K;
    let letters = [
        K::KEY_A,
        K::KEY_B,
        K::KEY_C,
        K::KEY_D,
        K::KEY_E,
        K::KEY_F,
        K::KEY_G,
        K::KEY_H,
        K::KEY_I,
        K::KEY_J,
        K::KEY_K,
        K::KEY_L,
        K::KEY_M,
        K::KEY_N,
        K::KEY_O,
        K::KEY_P,
        K::KEY_Q,
        K::KEY_R,
        K::KEY_S,
        K::KEY_T,
        K::KEY_U,
        K::KEY_V,
        K::KEY_W,
        K::KEY_X,
        K::KEY_Y,
        K::KEY_Z,
    ];
    let digits = [
        K::KEY_0,
        K::KEY_1,
        K::KEY_2,
        K::KEY_3,
        K::KEY_4,
        K::KEY_5,
        K::KEY_6,
        K::KEY_7,
        K::KEY_8,
        K::KEY_9,
    ];
    if c.is_ascii_lowercase() {
        return Some((letters[(c as u8 - b'a') as usize], false));
    }
    if c.is_ascii_uppercase() {
        return Some((letters[(c as u8 - b'A') as usize], true));
    }
    if c.is_ascii_digit() {
        return Some((digits[(c as u8 - b'0') as usize], false));
    }
    Some(match c {
        ' ' => (K::KEY_SPACE, false),
        '\n' => (K::KEY_ENTER, false),
        '\t' => (K::KEY_TAB, false),
        '-' => (K::KEY_MINUS, false),
        '_' => (K::KEY_MINUS, true),
        '=' => (K::KEY_EQUAL, false),
        '+' => (K::KEY_EQUAL, true),
        '[' => (K::KEY_LEFTBRACE, false),
        '{' => (K::KEY_LEFTBRACE, true),
        ']' => (K::KEY_RIGHTBRACE, false),
        '}' => (K::KEY_RIGHTBRACE, true),
        ';' => (K::KEY_SEMICOLON, false),
        ':' => (K::KEY_SEMICOLON, true),
        '\'' => (K::KEY_APOSTROPHE, false),
        '"' => (K::KEY_APOSTROPHE, true),
        '`' => (K::KEY_GRAVE, false),
        '~' => (K::KEY_GRAVE, true),
        '\\' => (K::KEY_BACKSLASH, false),
        '|' => (K::KEY_BACKSLASH, true),
        ',' => (K::KEY_COMMA, false),
        '<' => (K::KEY_COMMA, true),
        '.' => (K::KEY_DOT, false),
        '>' => (K::KEY_DOT, true),
        '/' => (K::KEY_SLASH, false),
        '?' => (K::KEY_SLASH, true),
        '!' => (K::KEY_1, true),
        '@' => (K::KEY_2, true),
        '#' => (K::KEY_3, true),
        '$' => (K::KEY_4, true),
        '%' => (K::KEY_5, true),
        '^' => (K::KEY_6, true),
        '&' => (K::KEY_7, true),
        '*' => (K::KEY_8, true),
        '(' => (K::KEY_9, true),
        ')' => (K::KEY_0, true),
        _ => return None,
    })
}

/// Parse "Ctrl+Shift+S" into keys, modifiers first.
pub fn parse_chord(chord: &str) -> Result<Vec<KeyCode>> {
    let parts: Vec<&str> = chord
        .split('+')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    if parts.is_empty() {
        bail!("empty key chord");
    }
    parts
        .iter()
        .map(|p| {
            named(p)
                .or_else(|| {
                    let mut cs = p.chars();
                    match (cs.next(), cs.next()) {
                        (Some(c), None) => char_key(c.to_ascii_lowercase()).map(|(k, _)| k),
                        _ => None,
                    }
                })
                .ok_or_else(|| anyhow!("unknown key {p:?} in {chord:?}"))
        })
        .collect()
}

pub fn can_type(text: &str) -> bool {
    text.chars().all(|c| char_key(c).is_some())
}

impl Keyboard {
    pub fn open() -> Result<Self> {
        let mut keys = AttributeSet::<KeyCode>::new();
        for code in 1..=248u16 {
            keys.insert(KeyCode::new(code));
        }
        let dev = VirtualDevice::builder()
            .context("cannot open /dev/uinput (run `parachute doctor` for the fix)")?
            .name("parachute virtual keyboard")
            .with_keys(&keys)?
            .build()
            .context("cannot create the virtual keyboard")?;
        // Give the compositor a moment to pick up the new device.
        sleep(Duration::from_millis(300));
        Ok(Self { dev })
    }

    fn emit(&mut self, key: KeyCode, down: bool) -> Result<()> {
        let ev = InputEvent::new(EventType::KEY.0, key.0, if down { 1 } else { 0 });
        self.dev.emit(&[ev])?;
        sleep(GAP);
        Ok(())
    }

    pub fn chord(&mut self, chord: &str) -> Result<()> {
        let keys = parse_chord(chord)?;
        for k in &keys {
            self.emit(*k, true)?;
        }
        for k in keys.iter().rev() {
            self.emit(*k, false)?;
        }
        Ok(())
    }

    /// Types `text`. `stop` is asked before each character.
    pub fn text(&mut self, text: &str, stop: &dyn Fn() -> bool) -> Result<()> {
        if !can_type(text) {
            bail!("text has characters the virtual keyboard cannot type (US layout only)");
        }
        for c in text.chars() {
            let Some((k, shift)) = char_key(c) else { continue };
            if stop() {
                bail!(STOPPED);
            }
            if shift {
                self.emit(KeyCode::KEY_LEFTSHIFT, true)?;
            }
            self.emit(k, true)?;
            self.emit(k, false)?;
            if shift {
                self.emit(KeyCode::KEY_LEFTSHIFT, false)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chords_parse() {
        assert_eq!(
            parse_chord("Ctrl+S").unwrap(),
            vec![KeyCode::KEY_LEFTCTRL, KeyCode::KEY_S]
        );
        assert_eq!(parse_chord("ctrl+shift+s").unwrap().len(), 3);
        assert!(parse_chord("Hyper+Q").is_err());
        assert!(can_type("Hello, world! ~/notes.txt"));
        assert!(!can_type("héllo"));
    }
}
