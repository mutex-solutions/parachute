// SPDX-License-Identifier: MIT
// The method (a keymap made for the text, on the key codes of printable keys, changed only
// between key presses) and the list of key codes are from wtype
// (https://github.com/atx/wtype), main.c, Copyright (c) 2019 Josef Gajdusek. Rewritten in Rust.
// See NOTICE at the repository root.
//! Types text a US keyboard does not have ("Xin chào", "café", “quotes”, emoji) through the
//! Wayland virtual keyboard protocol, which Hyprland, Sway and other wlroots desktops offer.
//!
//! The keyboard brings its own keymap, so each key means exactly one character of the text,
//! whatever layout the user has. The clipboard is not touched.
use anyhow::{Context, Result, bail};
use std::fmt::Write as _;
use std::io::Write as _;
use std::os::fd::AsFd;
use std::time::{Duration, Instant};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_registry, wl_seat::WlSeat};
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, delegate_noop};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1,
    zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
};

/// Linux codes of the printable keys. Chromium may go by a key's place, so no character may sit
/// on Escape, Backspace, Tab, Enter or a modifier.
const CODES: [u32; 48] = [
    2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 30, 31, 32, 33,
    34, 35, 36, 37, 38, 39, 40, 41, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 57,
];
const ENTER: u32 = 28;
const TAB: u32 = 15;
/// Time between key events, so that apps keep up.
const GAP: Duration = Duration::from_millis(2);
/// Time for an app to take over a new keymap.
const SETTLE: Duration = Duration::from_millis(30);

/// A piece of the text whose characters fit one keymap: the map, and the keys to press.
#[derive(Debug, PartialEq)]
struct Batch {
    keymap: String,
    keys: Vec<u32>,
}

/// Splits `text` into batches of at most [`CODES`] different characters each.
fn batches(text: &str) -> Vec<Batch> {
    let mut out = Vec::new();
    let mut chars: Vec<char> = Vec::new();
    let mut keys = Vec::new();
    for c in text.chars() {
        let key = match c {
            '\n' => ENTER,
            '\t' => TAB,
            _ => {
                let at = match chars.iter().position(|x| *x == c) {
                    Some(at) => at,
                    None => {
                        if chars.len() == CODES.len() {
                            out.push(Batch {
                                keymap: keymap(&chars),
                                keys: std::mem::take(&mut keys),
                            });
                            chars.clear();
                        }
                        chars.push(c);
                        chars.len() - 1
                    }
                };
                CODES[at]
            }
        };
        keys.push(key);
    }
    if !keys.is_empty() {
        out.push(Batch {
            keymap: keymap(&chars),
            keys,
        });
    }
    out
}

/// An XKB keymap with `chars` on [`CODES`], in order, and Enter and Tab in their own places.
fn keymap(chars: &[char]) -> String {
    let mut codes = String::new();
    let mut symbols = String::new();
    let named = [(ENTER, "Return".to_string()), (TAB, "Tab".to_string())];
    let typed = CODES
        .iter()
        .zip(chars)
        .map(|(code, c)| (*code, format!("U{:04X}", u32::from(*c))));
    for (code, symbol) in named.into_iter().chain(typed) {
        // XKB counts from 8. Writing to a String cannot fail.
        let _ = writeln!(codes, "<K{code}> = {};", code + 8);
        let _ = writeln!(symbols, "key <K{code}> {{[{symbol}]}};");
    }
    format!(
        "xkb_keymap {{\nxkb_keycodes \"parachute\" {{\nminimum = 8;\nmaximum = 255;\n{codes}}};\n\
         xkb_types \"parachute\" {{ include \"complete\" }};\n\
         xkb_compatibility \"parachute\" {{ include \"complete\" }};\n\
         xkb_symbols \"parachute\" {{\n{symbols}}};\n}};\n"
    )
}

/// The keyboard, made for one keymap and gone after it.
struct Vkbd {
    queue: EventQueue<Nothing>,
    keyboard: ZwpVirtualKeyboardV1,
    clock: Instant,
}

/// The Wayland events of these objects say nothing we need.
struct Nothing;

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Nothing {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
delegate_noop!(Nothing: ignore WlSeat);
delegate_noop!(Nothing: ZwpVirtualKeyboardManagerV1);
delegate_noop!(Nothing: ZwpVirtualKeyboardV1);

impl Vkbd {
    fn open() -> Result<Self> {
        let conn = Connection::connect_to_env().context("no Wayland desktop")?;
        let (globals, queue) = registry_queue_init::<Nothing>(&conn)?;
        let qh = queue.handle();
        let manager: ZwpVirtualKeyboardManagerV1 = globals
            .bind(&qh, 1..=1, ())
            .context("this desktop has no virtual keyboard protocol")?;
        let seat: WlSeat = globals.bind(&qh, 1..=7, ()).context("no seat")?;
        Ok(Self {
            keyboard: manager.create_virtual_keyboard(&seat, &qh, ()),
            queue,
            clock: Instant::now(),
        })
    }

    fn sync(&mut self) -> Result<()> {
        self.queue
            .roundtrip(&mut Nothing)
            .context("the desktop refused the virtual keyboard")?;
        Ok(())
    }

    fn use_keymap(&mut self, map: &str) -> Result<()> {
        const XKB_V1: u32 = 1;
        let mut file = std::fs::File::from(rustix::fs::memfd_create(
            "parachute-keymap",
            rustix::fs::MemfdFlags::CLOEXEC,
        )?);
        // The desktop reads a C string: the size counts the final NUL.
        file.write_all(map.as_bytes())?;
        file.write_all(&[0])?;
        self.keyboard
            .keymap(XKB_V1, file.as_fd(), u32::try_from(map.len() + 1)?);
        self.keyboard.modifiers(0, 0, 0, 0);
        self.sync()?;
        std::thread::sleep(SETTLE);
        Ok(())
    }

    fn press(&mut self, code: u32) -> Result<()> {
        for state in [1, 0] {
            // A millisecond clock; the protocol leaves its start open.
            let ms = self.clock.elapsed().as_millis() as u32;
            self.keyboard.key(ms, code, state);
            self.sync()?;
            std::thread::sleep(GAP);
        }
        Ok(())
    }

    fn type_batch(&mut self, batch: &Batch, stop: &dyn Fn() -> bool) -> Result<()> {
        self.use_keymap(&batch.keymap)?;
        for key in &batch.keys {
            if stop() {
                bail!(super::input::STOPPED);
            }
            self.press(*key)?;
        }
        Ok(())
    }
}

/// True when this desktop lets us bring a keyboard of our own.
pub fn available() -> bool {
    Vkbd::open().is_ok()
}

/// Types `text` into the focused window. `stop` is asked before each key.
pub fn type_text(text: &str, stop: &dyn Fn() -> bool) -> Result<()> {
    if let Some(c) = text.chars().find(|c| c.is_control() && !matches!(c, '\n' | '\t')) {
        bail!("the text holds a control character ({})", c.escape_default());
    }
    for b in batches(text) {
        // A keyboard of its own for each keymap: Hyprland does not tell apps about the second
        // keymap of the same one, and they would read its keys with the first.
        let mut kbd = Vkbd::open()?;
        let typed = kbd.type_batch(&b, stop);
        // The last keys must be read with this keymap, before the keyboard goes.
        std::thread::sleep(SETTLE);
        kbd.keyboard.destroy();
        let _ = kbd.queue.roundtrip(&mut Nothing);
        typed?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads a batch back the way an app does: the key's symbol in the keymap.
    fn read_back(b: &Batch) -> String {
        b.keys
            .iter()
            .map(|k| {
                let line = format!("key <K{k}> {{[");
                let at = b.keymap.find(&line).expect("the key is in the map") + line.len();
                let symbol = b.keymap[at..].split(']').next().unwrap();
                match symbol {
                    "Return" => '\n',
                    "Tab" => '\t',
                    u => char::from_u32(u32::from_str_radix(&u[1..], 16).unwrap()).unwrap(),
                }
            })
            .collect()
    }

    #[test]
    fn any_text_becomes_keys_and_back() {
        let alphabet: String = ('ạ'..='ỹ').collect();
        for text in [
            "Xin chào thế giới, café",
            "“Smart” quotes — and … €5\nnext line\tend",
            "日本語 🎉",
            alphabet.as_str(),
        ] {
            let all = batches(text);
            assert_eq!(all.iter().map(read_back).collect::<String>(), text);
        }
        assert_eq!(batches("café").len(), 1);
        assert_eq!(
            batches(&alphabet).len(),
            alphabet.chars().count().div_ceil(CODES.len())
        );
        assert!(batches("").is_empty());
    }

    #[test]
    fn no_character_sits_on_a_key_with_a_meaning() {
        // Escape, Backspace, Tab, Enter, Ctrl, Shift, Alt, Caps Lock, Super.
        for special in [1, 14, TAB, ENTER, 29, 42, 54, 56, 58, 97, 100, 125] {
            assert!(!CODES.contains(&special));
        }
    }

    #[test]
    fn control_characters_are_not_typed() {
        assert!(type_text("a\u{1b}b", &|| false).is_err());
    }
}
