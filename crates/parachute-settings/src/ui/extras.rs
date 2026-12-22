//! The rows that do something: test the model, pick a microphone, and the Help & about rows.

use super::{Ctx, parachute, run_async};
use crate::probe;
use adw::prelude::*;
use gtk::{gio, glib};
use std::rc::Rc;

pub fn action_row(title: &str, subtitle: &str) -> adw::ActionRow {
    adw::ActionRow::builder()
        .title(title)
        .subtitle(subtitle)
        .use_markup(false)
        .subtitle_lines(0)
        .focusable(false)
        .build()
}

pub fn button(label: &str) -> gtk::Button {
    let b = gtk::Button::builder()
        .label(label)
        .valign(gtk::Align::Center)
        .build();
    b.add_css_class("flat-line");
    b
}

fn set_result(row: &adw::ActionRow, class: &str, text: &str) {
    for c in ["result-ok", "result-bad", "result-busy"] {
        row.remove_css_class(c);
    }
    row.add_css_class(class);
    row.set_subtitle(text);
}

/// "Test connection": asks the endpoint for its model list. No tokens are spent.
pub fn model_test(ctx: &Rc<Ctx>) -> adw::ActionRow {
    const HELP: &str = "Asks the server for its list of models. Costs nothing.";
    let row = action_row("Test connection", HELP);
    let test = button("Test");
    row.add_suffix(&test);
    let (ctx, row2) = (ctx.clone(), row.clone());
    test.connect_clicked(move |b| {
        let plan = match probe::plan(&ctx.cfg.borrow()) {
            Ok(p) => p,
            Err(e) => return set_result(&row2, "result-bad", &e.to_string()),
        };
        set_result(
            &row2,
            "result-busy",
            &format!("Asking {} …", parachute_config::schema::public_url(&plan.url)),
        );
        b.set_sensitive(false);
        let (row, b) = (row2.clone(), b.clone());
        glib::spawn_future_local(async move {
            let outcome = gio::spawn_blocking(move || probe::run(&plan)).await;
            b.set_sensitive(true);
            match outcome {
                Ok(o) if o.ok => set_result(&row, "result-ok", &format!("✓  {}", o.text)),
                Ok(o) => set_result(&row, "result-bad", &format!("✗  {}", o.text)),
                Err(_) => set_result(&row, "result-bad", "✗  The test stopped unexpectedly. Try again."),
            }
        });
    });
    row
}

/// The microphone picker: one entry per card, by the name on its box. The names come from
/// `parachute listen --list-mics` (see [`parachute_config::mics`]).
pub fn mic_list(ctx: &Rc<Ctx>) -> adw::ActionRow {
    let row = action_row("Microphone", "Looking for microphones…");
    let model = gtk::StringList::new(&["Default input"]);
    let drop = gtk::DropDown::builder()
        .model(&model)
        .valign(gtk::Align::Center)
        .build();
    super::align_list(&drop);
    drop.set_sensitive(false);
    row.add_suffix(&drop);
    let mut cmd = parachute();
    // ALSA writes its probing errors to stderr: they are not microphones.
    cmd.args(["listen", "--list-mics"])
        .stderr(std::process::Stdio::null());
    let (row2, ctx) = (row.clone(), ctx.clone());
    run_async(cmd, move |ok, text| {
        let mics = if ok {
            parachute_config::mics::named(&text)
        } else {
            Vec::new()
        };
        if mics.is_empty() {
            row2.set_subtitle(if ok {
                "No microphone found. Plug one in and open this page again."
            } else {
                "The list is not available. Type a name below instead."
            });
            return;
        }
        row2.set_subtitle(
            match mics.len() {
                1 => "1 found on this computer.".to_string(),
                n => format!("{n} found on this computer."),
            }
            .as_str(),
        );
        for mic in &mics {
            model.append(&mic.label);
        }
        // Follow the setting: also when it is typed below or changed in the file.
        let ids: Vec<String> = mics.into_iter().map(|m| m.id).collect();
        let show = {
            let (drop, ids) = (drop.clone(), ids.clone());
            move |cfg: &parachute_config::Config| {
                let current = cfg.get("voice.mic").to_lowercase();
                let at = ids
                    .iter()
                    .position(|id| !current.is_empty() && id.to_lowercase() == current)
                    .map_or(0, |i| i + 1);
                drop.set_selected(u32::try_from(at).unwrap_or(0));
            }
        };
        show(&ctx.cfg.borrow());
        drop.set_sensitive(true);
        ctx.on_reload(show);
        let ctx = ctx.clone();
        drop.connect_selected_notify(move |d| {
            if ctx.loading() {
                return;
            }
            let id = (d.selected() as usize)
                .checked_sub(1)
                .and_then(|i| ids.get(i))
                .map_or("", String::as_str);
            if ctx.set("voice.mic", id) {
                ctx.refresh_rows();
            }
        });
    });
    row
}

/// Open a file or an address with the desktop's app for it; say so when there is none.
fn launch(ctx: &Ctx, uri: &str, otherwise: &str) {
    if gio::AppInfo::launch_default_for_uri(uri, gio::AppLaunchContext::NONE).is_err() {
        ctx.toast(otherwise);
    }
}

/// A row that opens something: its name, one line about it and a button.
fn link(ctx: &Rc<Ctx>, title: &str, subtitle: &str, label: &str, uri: String) -> adw::ActionRow {
    let row = action_row(title, subtitle);
    let open = button(label);
    open.set_tooltip_text(Some(&uri));
    row.add_suffix(&open);
    let ctx = ctx.clone();
    open.connect_clicked(move |_| launch(&ctx, &uri, "No app is set to open this"));
    row
}

/// Help and about: the guide, reporting a problem, the two files, the version.
pub fn about(ctx: &Rc<Ctx>, list: &gtk::ListBox) {
    const REPO: &str = env!("CARGO_PKG_REPOSITORY");
    let paths = ctx.cfg.borrow().paths.clone();
    let file = |p: &std::path::Path| gio::File::for_path(p).uri().to_string();
    for row in [
        link(
            ctx,
            "Guide",
            "How to set Parachute up and what you can ask it.",
            "Open guide",
            format!("{REPO}#readme"),
        ),
        link(
            ctx,
            "Report a problem",
            "Opens the issue list on GitHub. The report on the Self-test page helps to find the cause.",
            "Open issues",
            format!("{REPO}/issues"),
        ),
        link(
            ctx,
            "Settings file",
            &crate::form::short(&paths.config),
            "Open file",
            file(&paths.config),
        ),
        link(
            ctx,
            "API key file",
            &format!("{} · only you can read it", crate::form::short(&paths.secrets)),
            "Open file",
            file(&paths.secrets),
        ),
    ] {
        list.append(&row);
    }
    let version = action_row("Version", "Free and open source, Apache-2.0 licence.");
    let v = gtk::Label::builder()
        .label(env!("CARGO_PKG_VERSION"))
        .selectable(true)
        .build();
    v.add_css_class("check-detail");
    version.add_suffix(&v);
    list.append(&version);
}
