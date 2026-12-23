//! The Key bindings page: one list with every key. A key you can change has a button: press
//! it, then press the new keys (or type them in Hyprland's syntax). A notice on top says
//! when a key is chosen but Hyprland does not have it yet, or already uses it for something
//! else.

use super::extras::{action_row, button};
use super::{Ctx, parachute, run_async};
use crate::form;
use adw::prelude::*;
use gtk::{gdk, gio, glib};
use std::cell::RefCell;
use std::rc::Rc;

/// Where `parachute setup bindings` writes the keys.
pub fn bindings_file() -> std::path::PathBuf {
    let home = std::env::var_os("HOME").unwrap_or_default();
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map_or_else(
            || std::path::PathBuf::from(&home).join(".config"),
            std::path::PathBuf::from,
        );
    config.join("hypr/parachute.lua")
}

/// The keys the user can change: setting, title, what it does.
const OWN: &[(&str, &str, &str)] = &[
    (
        "keys.toggle",
        "Talk to Parachute",
        "Opens Parachute and listens. Press again to close it.",
    ),
    ("keys.stop", "Stop the work", "Works in every app."),
    ("keys.hold", "Hold to talk", "Hold, speak, let go. Optional."),
];

/// The keys that only work while the pill is on screen: title, when, keys.
const FIXED: &[(&str, &str, &str)] = &[
    (
        "Stop or close",
        "Stops the work. Press it again within 2.5 s to close Parachute.",
        "ESCAPE",
    ),
    (
        "Start the plan",
        "When Parachute shows a plan and waits for you.",
        "RETURN",
    ),
    (
        "Refuse",
        "Cancels a plan or an action. To allow an action, click its button: no key does that.",
        "ESCAPE",
    ),
];

fn keycaps(keys: &str) -> gtk::Box {
    let caps = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(5)
        .valign(gtk::Align::Center)
        .build();
    let names = parachute_config::keys::caps(keys);
    if names.is_empty() {
        let none = gtk::Label::new(Some("No key"));
        none.add_css_class("keycap");
        none.add_css_class("unset");
        caps.append(&none);
    }
    for name in names {
        let l = gtk::Label::new(Some(&name));
        l.add_css_class("keycap");
        caps.append(&l);
    }
    caps
}

/// Ask the compositor to hand all keys to this window (`on`), or give them back: without
/// it, pressing a key that Hyprland already uses would run that instead of arriving here.
fn grab(widget: &impl IsA<gtk::Widget>, on: bool) {
    let surface = widget.native().and_then(|n| n.surface());
    if let Some(top) = surface.and_then(|s| s.downcast::<gdk::Toplevel>().ok()) {
        if on {
            top.inhibit_system_shortcuts(None::<&gdk::Event>);
        } else {
            top.restore_system_shortcuts();
        }
    }
}

/// One changeable key: keycaps and "Change", or a field that takes the pressed keys.
fn own_row(ctx: &Rc<Ctx>, path: &'static str, title: &str, what: &str) -> adw::ActionRow {
    let row = action_row(title, what);
    row.set_tooltip_text(Some(&format!("{path} in config.toml")));
    let show = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(14)
        .valign(gtk::Align::Center)
        .build();
    let caps = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    let change = button("Change");
    change.set_tooltip_text(Some(&format!("Change the key for “{title}”")));
    show.append(&caps);
    show.append(&change);

    let edit = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(8)
        .valign(gtk::Align::Center)
        .visible(false)
        .build();
    let field = gtk::Entry::builder()
        .placeholder_text("Press the new keys")
        .width_request(230)
        .build();
    field.add_css_class("keys");
    let clear = button("Remove key");
    let cancel = button("Cancel");
    edit.append(&field);
    edit.append(&clear);
    edit.append(&cancel);
    row.add_suffix(&show);
    row.add_suffix(&edit);

    // The row as it is when nothing is recorded.
    let calm: Rc<dyn Fn()> = {
        let (row, field, what) = (row.clone(), field.clone(), what.to_string());
        Rc::new(move || {
            field.remove_css_class("error");
            row.remove_css_class("result-bad");
            row.set_subtitle(&what);
        })
    };
    // Back to the keycaps; the keyboard stays on this row.
    let done: Rc<dyn Fn()> = {
        let (show, edit, change, calm) = (show.clone(), edit.clone(), change.clone(), calm.clone());
        Rc::new(move || {
            calm();
            grab(&edit, false);
            edit.set_visible(false);
            show.set_visible(true);
            change.grab_focus();
        })
    };
    let store: Rc<dyn Fn(&str)> = {
        let (ctx, done) = (ctx.clone(), done.clone());
        let (row, field) = (row.clone(), field.clone());
        Rc::new(move |keys| {
            if let Some(other) = used_by(&ctx.cfg.borrow(), path, keys) {
                // Said in the row, like every wrong value.
                field.add_css_class("error");
                field.set_text("");
                row.add_css_class("result-bad");
                row.set_subtitle(&format!(
                    "{} is already used for “{other}”. Press other keys.",
                    parachute_config::keys::pretty(keys)
                ));
                return;
            }
            if ctx.set(path, keys) {
                done();
                ctx.refresh_rows();
            }
        })
    };
    {
        let (show, edit, field, row) = (show.clone(), edit.clone(), field.clone(), row.clone());
        change.connect_clicked(move |_| {
            row.set_subtitle("Press the keys together, or cancel.");
            field.set_text("");
            show.set_visible(false);
            edit.set_visible(true);
            field.grab_focus();
            grab(&field, true);
        });
    }
    {
        let done = done.clone();
        cancel.connect_clicked(move |_| done());
    }
    {
        let store = store.clone();
        clear.connect_clicked(move |_| store(""));
    }
    {
        // Typed by hand, in Hyprland's syntax: Enter saves.
        let store = store.clone();
        field.connect_activate(move |f| {
            let text = f.text();
            if !text.trim().is_empty() {
                store(text.trim());
            }
        });
    }
    // Leaving the field gives the keys back to the desktop; going to another row ends the
    // recording, so only one row records. (A window that loses focus keeps it open.)
    let focus = gtk::EventControllerFocus::new();
    {
        let (show, edit, calm) = (show.clone(), edit.clone(), calm.clone());
        focus.connect_leave(move |_| {
            grab(&edit, false);
            let active = edit
                .root()
                .and_downcast::<gtk::Window>()
                .is_some_and(|w| w.is_active());
            if active {
                calm();
                edit.set_visible(false);
                show.set_visible(true);
            }
        });
    }
    edit.add_controller(focus);
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed(move |_, key, _, mods| {
        let has = |m: gdk::ModifierType| mods.contains(m);
        let (shift, ctrl, alt) = (
            has(gdk::ModifierType::SHIFT_MASK),
            has(gdk::ModifierType::CONTROL_MASK),
            has(gdk::ModifierType::ALT_MASK),
        );
        let meta = has(gdk::ModifierType::SUPER_MASK) || has(gdk::ModifierType::META_MASK);
        if key == gdk::Key::Escape && !(shift || ctrl || alt || meta) {
            done();
            return glib::Propagation::Stop;
        }
        let name = key.to_lower().name().unwrap_or_default();
        // The modifiers themselves: wait for the key that follows.
        if name.ends_with("_L") || name.ends_with("_R") || name.starts_with("ISO_") {
            return glib::Propagation::Proceed;
        }
        match form::chord(meta, ctrl, shift, alt, &name) {
            Some(keys) => {
                store(&keys);
                glib::Propagation::Stop
            }
            None => glib::Propagation::Proceed,
        }
    });
    field.add_controller(keys);

    ctx.on_reload(move |cfg| {
        while let Some(child) = caps.first_child() {
            caps.remove(&child);
        }
        caps.append(&keycaps(&cfg.get(path)));
    });
    row
}

/// The title of the other action that already has `keys`.
fn used_by(cfg: &parachute_config::Config, path: &str, keys: &str) -> Option<&'static str> {
    let same = |a: &str, b: &str| {
        let plain = |k: &str| k.split_whitespace().collect::<String>().to_lowercase();
        !a.trim().is_empty() && plain(a) == plain(b)
    };
    OWN.iter()
        .find(|(p, ..)| *p != path && same(keys, &cfg.get(p)))
        .map(|(_, title, _)| *title)
}

/// The chosen keys that Hyprland does not have yet, as people read them.
fn missing(cfg: &parachute_config::Config) -> Vec<String> {
    // Without the comment lines: the file's header shows an example key.
    let written: String = std::fs::read_to_string(bindings_file())
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.trim_start().starts_with("--"))
        .collect::<Vec<_>>()
        .join("\n");
    OWN.iter()
        .map(|(path, ..)| cfg.get(path))
        .filter(|keys| !keys.trim().is_empty() && !written.contains(&format!("\"{}\"", keys.trim())))
        .map(|keys| parachute_config::keys::pretty(&keys))
        .collect()
}

/// What the notice says about the keys in `missing` (never empty).
fn notice_text(missing: &[String]) -> String {
    match missing {
        [first @ .., last] if !first.is_empty() => {
            format!("{} and {last} do not work yet.", first.join(", "))
        }
        _ => format!("{} does not work yet.", missing.concat()),
    }
}

fn list() -> gtk::ListBox {
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .build();
    list.add_css_class("flat");
    list
}

/// The page's content.
pub fn page(ctx: &Rc<Ctx>) -> gtk::Widget {
    let column = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .build();
    let notice = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(12)
        .margin_bottom(6)
        .visible(false)
        .build();
    notice.add_css_class("notice");
    let text = gtk::Label::builder().xalign(0.0).hexpand(true).wrap(true).build();
    let write = gtk::Button::builder()
        .label("Turn on")
        .valign(gtk::Align::Center)
        .build();
    write.add_css_class("primary");
    notice.append(&text);
    notice.append(&write);
    column.append(&notice);
    // A key that Hyprland already uses for something else: said before anything is written.
    let clash = gtk::Label::builder()
        .xalign(0.0)
        .wrap(true)
        .margin_bottom(6)
        .visible(false)
        .build();
    clash.add_css_class("clash");
    column.append(&clash);

    let own = list();
    for (path, title, what) in OWN {
        own.append(&own_row(ctx, path, title, what));
    }
    column.append(&own);
    let heading = gtk::Label::builder()
        .label("While Parachute is on screen")
        .xalign(0.0)
        .margin_top(18)
        .build();
    heading.add_css_class("group-title");
    column.append(&heading);
    let fixed = list();
    for (title, when, keys) in FIXED {
        let row = action_row(title, when);
        row.add_suffix(&keycaps(keys));
        fixed.append(&row);
    }
    let file = action_row("Key file", &form::short(&bindings_file()));
    let again = button("Write again");
    again.set_tooltip_text(Some("Write the keys above into this file and reload Hyprland"));
    let open = button("Open file");
    file.add_suffix(&again);
    file.add_suffix(&open);
    fixed.append(&file);
    column.append(&fixed);

    // The clashes found last, as one sentence each (empty: none).
    let clashes: Rc<RefCell<Vec<String>>> = Rc::default();
    let refresh: Rc<dyn Fn(&parachute_config::Config)> = {
        let (notice, write, file) = (notice.clone(), write.clone(), file.clone());
        let clashes = clashes.clone();
        Rc::new(move |cfg| {
            let missing = missing(cfg);
            if !missing.is_empty() {
                text.set_label(&notice_text(&missing));
            }
            notice.set_visible(!missing.is_empty());
            let exists = bindings_file().is_file();
            file.set_visible(exists);
            // Ask Hyprland (through `parachute setup conflicts`) whether a key is taken.
            let mut cmd = parachute();
            cmd.args(["setup", "conflicts"]);
            let (clash, clashes, write) = (clash.clone(), clashes.clone(), write.clone());
            run_async(cmd, move |ok, out| {
                let found = if ok {
                    form::conflict_lines(&out)
                } else {
                    Vec::new()
                };
                clash.set_label(&format!(
                    "{}.\nBoth would run. Choose another key, or turn it on anyway.",
                    found.join(".\n")
                ));
                clash.set_visible(!found.is_empty());
                write.set_label(if found.is_empty() {
                    "Turn on"
                } else {
                    "Turn on anyway"
                });
                *clashes.borrow_mut() = found;
            });
        })
    };
    {
        let refresh = refresh.clone();
        ctx.on_reload(move |cfg| refresh(cfg));
    }
    {
        let write = write.clone();
        again.connect_clicked(move |_| write.emit_clicked());
    }
    {
        let ctx = ctx.clone();
        write.connect_clicked(move |b| {
            b.set_sensitive(false);
            let mut cmd = parachute();
            cmd.args(["setup", "bindings", "--yes"]);
            let (ctx, refresh, b, clashes) = (ctx.clone(), refresh.clone(), b.clone(), clashes.clone());
            run_async(cmd, move |ok, out| {
                b.set_sensitive(true);
                let taken = clashes.borrow().first().cloned();
                refresh(&ctx.cfg.borrow());
                if ok {
                    match taken {
                        Some(t) => ctx.toast(&format!("Keys are on, but {t}")),
                        None => ctx.toast("Keys are on"),
                    }
                } else {
                    let last = out.lines().rev().find(|l| !l.trim().is_empty());
                    ctx.toast(&format!(
                        "The keys were not written: {}",
                        last.unwrap_or("no reason was given")
                    ));
                }
            });
        });
    }
    {
        let ctx = ctx.clone();
        open.connect_clicked(move |_| {
            let uri = gio::File::for_path(bindings_file()).uri();
            if gio::AppInfo::launch_default_for_uri(&uri, gio::AppLaunchContext::NONE).is_err() {
                ctx.toast("No app is set to open this file");
            }
        });
    }
    column.upcast()
}

#[cfg(test)]
mod tests {
    use super::{notice_text, used_by};

    #[test]
    fn one_key_does_one_thing() {
        let cfg =
            parachute_config::Config::load_from(parachute_config::Paths::in_dir("/nonexistent/parachute"))
                .unwrap();
        let stop = cfg.get("keys.stop");
        assert_eq!(
            used_by(&cfg, "keys.toggle", &stop.to_lowercase()),
            Some("Stop the work")
        );
        assert_eq!(used_by(&cfg, "keys.stop", &stop), None);
        assert_eq!(used_by(&cfg, "keys.hold", ""), None);
    }

    #[test]
    fn the_notice_names_the_keys() {
        let keys = |n: usize| {
            ["Super + A", "Super + B", "Super + C"][..n]
                .iter()
                .map(|s| (*s).to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(notice_text(&keys(1)), "Super + A does not work yet.");
        assert_eq!(notice_text(&keys(2)), "Super + A and Super + B do not work yet.");
        assert_eq!(
            notice_text(&keys(3)),
            "Super + A, Super + B and Super + C do not work yet."
        );
    }
}
