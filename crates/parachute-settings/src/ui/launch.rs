//! The App commands page: an editable list of app name → command line, stored in
//! `launch.json` next to `config.toml`.

use super::Ctx;
use adw::prelude::*;
use gtk::glib;
use parachute_config::launch;
use std::cell::RefCell;
use std::rc::Rc;

type Fields = Rc<RefCell<Vec<(gtk::Entry, gtk::Entry)>>>;

/// Write every complete line of the list to `launch.json`.
fn save(ctx: &Ctx, fields: &Fields) {
    let mut map = launch::Overrides::new();
    for (app, command) in fields.borrow().iter() {
        let (app, words) = (
            app.text().trim().to_string(),
            launch::split_command(&command.text()),
        );
        if !app.is_empty() && !words.is_empty() {
            map.insert(app, words);
        }
    }
    let paths = ctx.cfg.borrow().paths.clone();
    if launch::load(&paths).ok().as_ref() == Some(&map) {
        return;
    }
    match launch::save(&paths, &map) {
        Ok(()) => ctx.toast("Saved"),
        Err(e) => ctx.toast(&format!("{e:#}")),
    }
}

fn add_line(ctx: &Rc<Ctx>, list: &gtk::Box, empty: &gtk::Label, fields: &Fields, app: &str, command: &str) {
    empty.set_visible(false);
    let line = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(8)
        .build();
    let app_entry = gtk::Entry::builder()
        .text(app)
        .placeholder_text("App, e.g. chromium")
        .width_request(170)
        .build();
    let command_entry = gtk::Entry::builder()
        .text(command)
        .placeholder_text("Command, e.g. chromium --profile-directory=Work")
        .hexpand(true)
        .build();
    let remove = gtk::Button::builder()
        .label("✕")
        .tooltip_text("Remove this app")
        .build();
    remove.add_css_class("icon");
    line.append(&app_entry);
    line.append(&command_entry);
    line.append(&remove);
    list.append(&line);
    fields
        .borrow_mut()
        .push((app_entry.clone(), command_entry.clone()));

    let pending: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
    for entry in [&app_entry, &command_entry] {
        let (ctx, fields, pending) = (ctx.clone(), fields.clone(), pending.clone());
        entry.connect_changed(move |_| {
            if let Some(id) = pending.take() {
                id.remove();
            }
            let (ctx, fields, pending2) = (ctx.clone(), fields.clone(), pending.clone());
            let id = glib::timeout_add_local_once(std::time::Duration::from_millis(500), move || {
                pending2.take();
                save(&ctx, &fields);
            });
            pending.replace(Some(id));
        });
    }
    let (ctx, list, fields, empty) = (ctx.clone(), list.clone(), fields.clone(), empty.clone());
    remove.connect_clicked(move |_| {
        fields.borrow_mut().retain(|(a, _)| a != &app_entry);
        list.remove(&line);
        empty.set_visible(list.first_child().is_none());
        save(&ctx, &fields);
    });
}

/// The list and its "Add" button.
pub fn editor(ctx: &Rc<Ctx>) -> gtk::Widget {
    let column = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .build();
    let list = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .build();
    let fields: Fields = Rc::new(RefCell::new(Vec::new()));
    let paths = ctx.cfg.borrow().paths.clone();
    let note = gtk::Label::builder().xalign(0.0).wrap(true).build();
    note.add_css_class("page-help");
    // Nothing listed yet: say so, instead of a lone button.
    let empty = gtk::Label::builder()
        .label("No app has its own command yet.")
        .xalign(0.0)
        .build();
    empty.add_css_class("empty");
    match launch::load(&paths) {
        Ok(map) => {
            for (app, words) in &map {
                add_line(ctx, &list, &empty, &fields, app, &launch::join_command(words));
            }
            note.set_label("Use the name you would say. Apps that are not listed open the usual way.");
        }
        Err(e) => note.set_label(&format!("{e:#}")),
    }
    column.append(&list);
    column.append(&empty);
    let add = gtk::Button::builder()
        .label("Add app")
        .halign(gtk::Align::Start)
        .build();
    add.add_css_class("flat-line");
    {
        let (ctx, list, fields, empty) = (ctx.clone(), list.clone(), fields.clone(), empty.clone());
        add.connect_clicked(move |_| {
            add_line(&ctx, &list, &empty, &fields, "", "");
            if let Some((app, _)) = fields.borrow().last() {
                app.grab_focus();
            }
        });
    }
    column.append(&add);
    column.append(&note);
    let file = gtk::Label::builder()
        .label(format!("Saved in {}", crate::form::short(&paths.launch)))
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .selectable(true)
        .build();
    file.add_css_class("also");
    column.append(&file);
    column.upcast()
}
