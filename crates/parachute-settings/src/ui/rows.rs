//! One row per setting: a title, the schema's sentence under it, and the control at the end.

use super::Ctx;
use crate::copy;
use crate::form::{self, Control, Row};
use adw::prelude::*;
use gtk::glib;
use parachute_config::{Config, Source};
use std::cell::RefCell;
use std::rc::Rc;

/// The width of every text field and of every number field, so their edges line up.
const TEXT_WIDTH: i32 = 250;
const NUMBER_WIDTH: i32 = 130;

/// An empty row with the key's title and help.
fn base(row: &Row) -> adw::ActionRow {
    let r = adw::ActionRow::builder()
        .title(copy::title(row.key))
        .subtitle(copy::hint(row.key))
        .use_markup(false)
        .subtitle_lines(0)
        .tooltip_text(form::tooltip(row.key))
        .build();
    // Two lines, so a narrow window wraps a title instead of cutting it.
    r.set_title_lines(0);
    // Tab goes from control to control, not through the rows around them.
    r.set_focusable(false);
    r
}

/// Under the help: say so when an environment variable overrides the file.
fn note_override(r: &adw::ActionRow, row: &Row, cfg: &Config) {
    let (value, source) = cfg.effective(row.key.path);
    let help_full = form::tooltip(row.key);
    if source == Source::Env {
        let shown = if row.key.is_secret() {
            parachute_config::store::mask(&value)
        } else {
            value
        };
        let env = row.key.env.unwrap_or("the environment");
        r.set_subtitle(&format!(
            "Set by {env} in your environment. That wins over this field."
        ));
        r.set_tooltip_text(Some(&format!(
            "{help_full}\n\nThe environment variable {env} = {shown} overrides the file."
        )));
        r.add_css_class("overridden");
    } else {
        r.set_subtitle(&copy::hint(row.key));
        r.set_tooltip_text(Some(&help_full));
        r.remove_css_class("overridden");
    }
}

/// Build the row for a setting.
pub fn build(ctx: &Rc<Ctx>, row: &Row) -> gtk::Widget {
    match row.control {
        Control::Switch => switch(ctx, *row),
        Control::Choice(words) => choice(ctx, *row, words),
        Control::Segments(words) => segments(ctx, *row, words),
        Control::Entry => entry(ctx, *row, false),
        Control::Secret => entry(ctx, *row, true),
    }
}

fn switch(ctx: &Rc<Ctx>, row: Row) -> gtk::Widget {
    let r = base(&row);
    let sw = gtk::Switch::builder().valign(gtk::Align::Center).build();
    r.add_suffix(&sw);
    r.set_activatable_widget(Some(&sw));
    let path = row.key.path;
    {
        let ctx = ctx.clone();
        sw.connect_active_notify(move |sw| {
            ctx.set(path, if sw.is_active() { "true" } else { "false" });
        });
    }
    {
        let (r, sw) = (r.clone(), sw.clone());
        ctx.on_reload(move |cfg| {
            sw.set_active(cfg.get_bool(path));
            note_override(&r, &row, cfg);
        });
    }
    r.upcast()
}

fn choice(ctx: &Rc<Ctx>, row: Row, words: &'static [&'static str]) -> gtk::Widget {
    let r = base(&row);
    let shown: Vec<String> = words.iter().map(|w| copy::choice(row.key.path, w)).collect();
    let shown: Vec<&str> = shown.iter().map(String::as_str).collect();
    let drop = gtk::DropDown::from_strings(&shown);
    super::align_list(&drop);
    drop.set_valign(gtk::Align::Center);
    r.add_suffix(&drop);
    let path = row.key.path;
    {
        let ctx = ctx.clone();
        drop.connect_selected_notify(move |d| {
            if let Some(word) = words.get(d.selected() as usize) {
                ctx.set(path, word);
            }
        });
    }
    {
        let (r, drop) = (r.clone(), drop.clone());
        ctx.on_reload(move |cfg| {
            let value = cfg.get(path);
            let index = words.iter().position(|w| *w == value).unwrap_or(0);
            drop.set_selected(u32::try_from(index).unwrap_or(0));
            note_override(&r, &row, cfg);
        });
    }
    r.upcast()
}

/// The turn preset: three buttons side by side, and what the chosen one means underneath.
fn segments(ctx: &Rc<Ctx>, row: Row, words: &'static [&'static str]) -> gtk::Widget {
    let r = base(&row);
    let group = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .valign(gtk::Align::Center)
        .build();
    group.add_css_class("linked");
    group.add_css_class("segments");
    let path = row.key.path;
    let mut buttons: Vec<gtk::ToggleButton> = Vec::new();
    for word in words {
        let b = gtk::ToggleButton::builder()
            .label(copy::choice(path, word))
            .build();
        if let Some(first) = buttons.first() {
            b.set_group(Some(first));
        }
        let (ctx, r) = (ctx.clone(), r.clone());
        b.connect_toggled(move |b| {
            if b.is_active() {
                r.set_subtitle(&form::preset_summary(word));
                ctx.set(path, word);
            }
        });
        group.append(&b);
        buttons.push(b);
    }
    r.add_suffix(&group);
    {
        let r = r.clone();
        ctx.on_reload(move |cfg| {
            let value = cfg.get(path);
            let index = words.iter().position(|w| *w == value).unwrap_or(0);
            if let Some(b) = buttons.get(index) {
                b.set_active(true);
            }
            r.set_subtitle(&form::preset_summary(&value));
        });
    }
    r.upcast()
}

/// A text or number field. Typing saves after a short pause; a value that does not fit
/// turns the field red and is not saved; an empty field removes the key.
fn entry(ctx: &Rc<Ctx>, row: Row, secret: bool) -> gtk::Widget {
    let r = base(&row);
    let path = row.key.path;
    let numeric = matches!(
        row.key.kind,
        parachute_config::Kind::Int { .. } | parachute_config::Kind::Float { .. }
    );
    let field: gtk::Widget = if secret {
        gtk::PasswordEntry::builder()
            .show_peek_icon(true)
            .placeholder_text(form::placeholder(row.key))
            .valign(gtk::Align::Center)
            .width_request(TEXT_WIDTH)
            .width_chars(4)
            .max_width_chars(4)
            .build()
            .upcast()
    } else {
        let e = gtk::Entry::builder()
            .placeholder_text(form::placeholder(row.key))
            .valign(gtk::Align::Center)
            .width_request(if numeric { NUMBER_WIDTH } else { TEXT_WIDTH })
            .width_chars(4)
            .max_width_chars(4)
            .build();
        // An empty field shows the default: that is the value in use, so it reads as one.
        if !row.key.default.is_empty() {
            e.add_css_class("has-default");
        }
        e.upcast()
    };
    match copy::unit(path) {
        // The unit stands inside the field, at its end.
        Some(unit) => {
            let label = gtk::Label::builder()
                .label(unit)
                .halign(gtk::Align::End)
                .valign(gtk::Align::Center)
                .margin_end(12)
                .can_target(false)
                .build();
            label.add_css_class("unit");
            let over = gtk::Overlay::builder()
                .child(&field)
                .valign(gtk::Align::Center)
                .build();
            over.add_overlay(&label);
            r.add_suffix(&over);
        }
        None => r.add_suffix(&field),
    }
    let editable = field.clone().dynamic_cast::<gtk::Editable>().ok();
    let Some(editable) = editable else {
        return r.upcast();
    };
    let pending: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
    {
        let (ctx, field, pending, r) = (ctx.clone(), field.clone(), pending.clone(), r.clone());
        editable.connect_changed(move |e| {
            if ctx.loading() {
                return;
            }
            if let Some(id) = pending.take() {
                id.remove();
            }
            let text = e.text().to_string();
            let fits = text.trim().is_empty() || row.key.check(&text).is_ok();
            if fits {
                field.remove_css_class("error");
                if r.has_css_class("result-bad") {
                    r.remove_css_class("result-bad");
                    note_override(&r, &row, &ctx.cfg.borrow());
                }
            } else {
                // Said in the row itself: a red field alone does not tell what is wrong.
                field.add_css_class("error");
                r.add_css_class("result-bad");
                r.set_subtitle(&form::problem(row.key));
                return;
            }
            let (ctx, pending2) = (ctx.clone(), pending.clone());
            let id = glib::timeout_add_local_once(std::time::Duration::from_millis(400), move || {
                pending2.take();
                ctx.set(path, &text);
            });
            pending.replace(Some(id));
        });
    }
    {
        let r = r.clone();
        ctx.on_reload(move |cfg| {
            note_override(&r, &row, cfg);
            // Do not pull the text from under someone typing.
            let typing = field.has_focus() || field.first_child().is_some_and(|c| c.has_focus());
            let value = cfg.file_value(path).unwrap_or_default();
            if !typing && editable.text() != value {
                editable.set_text(&value);
            }
        });
    }
    r.upcast()
}
