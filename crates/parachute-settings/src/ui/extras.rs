//! The rows that do something: test the model, list microphones, install the key bindings,
//! run the self-test and the doctor.

use super::{Ctx, parachute, run_async};
use crate::{probe, report};
use adw::prelude::*;
use gtk::{gio, glib};
use std::rc::Rc;

fn action_row(title: &str, subtitle: &str) -> adw::ActionRow {
    adw::ActionRow::builder()
        .title(title)
        .subtitle(subtitle)
        .use_markup(false)
        .subtitle_lines(3)
        .focusable(false)
        .build()
}

fn button(label: &str) -> gtk::Button {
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
    const HELP: &str = "asks the endpoint for its list of models · spends no tokens";
    let row = action_row("Test connection", HELP);
    let test = button("Test");
    row.add_suffix(&test);
    let (ctx, row2) = (ctx.clone(), row.clone());
    test.connect_clicked(move |b| {
        let plan = probe::plan(&ctx.cfg.borrow());
        set_result(&row2, "result-busy", &format!("Asking {} …", plan.url));
        b.set_sensitive(false);
        let (row, b) = (row2.clone(), b.clone());
        glib::spawn_future_local(async move {
            let outcome = gio::spawn_blocking(move || probe::run(&plan)).await;
            b.set_sensitive(true);
            match outcome {
                Ok(o) if o.ok => set_result(&row, "result-ok", &format!("✓  {}", o.text)),
                Ok(o) => set_result(&row, "result-bad", &format!("✗  {}", o.text)),
                Err(_) => set_result(&row, "result-bad", "✗  the test crashed"),
            }
        });
    });
    row
}

/// The microphones `parachute listen --list-mics` finds; picking one fills the field above.
pub fn mic_list(ctx: &Rc<Ctx>) -> adw::ActionRow {
    let row = action_row("Detected microphones", "looking for microphones …");
    let model = gtk::StringList::new(&["Default input"]);
    let drop = gtk::DropDown::builder()
        .model(&model)
        .valign(gtk::Align::Center)
        .build();
    drop.set_sensitive(false);
    row.add_suffix(&drop);
    {
        let (ctx, model) = (ctx.clone(), model.clone());
        drop.connect_selected_notify(move |d| {
            if !d.is_sensitive() {
                return;
            }
            let name = match d.selected() {
                0 => String::new(),
                i => model.string(i).map(|s| s.to_string()).unwrap_or_default(),
            };
            if ctx.set("voice.mic", &name) {
                ctx.refresh_rows();
            }
        });
    }
    let mut cmd = parachute();
    cmd.args(["listen", "--list-mics"]);
    let (row2, ctx) = (row.clone(), ctx.clone());
    run_async(cmd, move |ok, text| {
        let mics: Vec<String> = text
            .lines()
            .map(|l| l.trim().trim_start_matches(['*', '-', ' ']).to_string())
            .filter(|l| !l.is_empty() && !l.ends_with(':'))
            .collect();
        if !ok || mics.is_empty() {
            row2.set_subtitle(
                "Could not list microphones (is the parachute command installed?). Type a name above.",
            );
            return;
        }
        row2.set_subtitle(&format!(
            "{} found. Pick one, or type part of a name above.",
            mics.len()
        ));
        let current = ctx.cfg.borrow().get("voice.mic");
        let mut selected = 0;
        for (i, mic) in mics.iter().enumerate() {
            model.append(mic);
            if !current.is_empty() && mic.to_lowercase().contains(&current.to_lowercase()) {
                selected = u32::try_from(i + 1).unwrap_or(0);
            }
        }
        drop.set_selected(selected);
        drop.set_sensitive(true);
    });
    row
}

/// Where `parachute setup bindings` writes the keys.
fn bindings_file() -> std::path::PathBuf {
    let home = std::env::var_os("HOME").unwrap_or_default();
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map_or_else(
            || std::path::PathBuf::from(&home).join(".config"),
            std::path::PathBuf::from,
        );
    config.join("hypr/parachute.lua")
}

fn bindings_status(row: &adw::ActionRow) {
    let file = bindings_file();
    if file.is_file() {
        set_result(
            row,
            "result-ok",
            &format!("✓  installed in {}", crate::form::short(&file)),
        );
    } else {
        set_result(
            row,
            "result-busy",
            "not installed yet · Apply writes them to ~/.config/hypr/parachute.lua",
        );
    }
}

/// Whether the keys are installed in Hyprland, and a button that installs them.
pub fn bindings(ctx: &Rc<Ctx>) -> adw::ActionRow {
    let row = action_row("Hyprland", "");
    bindings_status(&row);
    let apply = button("Apply to Hyprland");
    row.add_suffix(&apply);
    let (ctx, row2) = (ctx.clone(), row.clone());
    apply.connect_clicked(move |b| {
        b.set_sensitive(false);
        let mut cmd = parachute();
        cmd.args(["setup", "bindings", "--yes"]);
        let (ctx, row, b) = (ctx.clone(), row2.clone(), b.clone());
        run_async(cmd, move |ok, text| {
            b.set_sensitive(true);
            if ok {
                bindings_status(&row);
                ctx.toast("Key bindings applied");
            } else {
                let last = text
                    .lines()
                    .rev()
                    .find(|l| !l.trim().is_empty())
                    .unwrap_or("it failed");
                set_result(&row, "result-bad", &format!("✗  {last}"));
            }
        });
    });
    row
}

/// Show the outcome of `parachute demo|doctor --json` as a checklist, or as plain text when
/// it is not a report. Returns the text for "Copy report".
fn show_report(into: &gtk::Box, command: &str, ok: bool, output: &str) -> String {
    while let Some(child) = into.first_child() {
        into.remove(&child);
    }
    let output = strip_ansi(output);
    let Some(checks) = report::parse(&output) else {
        let missing = output.contains("unrecognized subcommand") || output.contains("cannot run it");
        let text = if missing {
            format!("This build of parachute has no `{command}` command.")
        } else if output.trim().is_empty() {
            if ok {
                "Passed.".to_string()
            } else {
                "It failed without saying why.".to_string()
            }
        } else {
            output.trim().to_string()
        };
        let label = gtk::Label::builder()
            .label(&text)
            .xalign(0.0)
            .wrap(true)
            .selectable(true)
            .build();
        label.add_css_class(if ok { "check-detail" } else { "check-bad" });
        into.append(&label);
        return text;
    };
    let grid = gtk::Grid::builder().column_spacing(16).row_spacing(11).build();
    for (i, check) in checks.iter().enumerate() {
        let row = i32::try_from(i).unwrap_or(0);
        let mark = gtk::Label::builder()
            .label(check.status.mark())
            .xalign(0.0)
            .yalign(0.0)
            .build();
        mark.add_css_class(check.status.class());
        let name = gtk::Label::builder()
            .label(&check.name)
            .xalign(0.0)
            .yalign(0.0)
            .width_request(190)
            .build();
        name.add_css_class("check-name");
        let mut detail_text = check.detail.clone();
        if let Some(fix) = &check.fix {
            detail_text.push_str(&format!("\n→ {fix}"));
        }
        let detail = gtk::Label::builder()
            .label(&detail_text)
            .xalign(0.0)
            .wrap(true)
            .hexpand(true)
            .selectable(true)
            .build();
        detail.add_css_class("check-detail");
        grid.attach(&mark, 0, row, 1, 1);
        grid.attach(&name, 1, row, 1, 1);
        grid.attach(&detail, 2, row, 1, 1);
    }
    into.append(&grid);
    let sum = gtk::Label::builder()
        .label(report::summary(&checks))
        .xalign(0.0)
        .margin_top(6)
        .build();
    sum.add_css_class("check-detail");
    into.append(&sum);
    format!("$ parachute {command}\n{}", report::text(&checks))
}

/// The self-test: the checklist, then "Run self-test", "Run doctor" and "Copy report".
pub fn self_test(ctx: &Rc<Ctx>) -> gtk::Widget {
    let column = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(20)
        .build();
    let result = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .margin_top(6)
        .build();
    let hint = gtk::Label::builder()
        .label("Self-test: Parachute opens a small window of its own and drives it with a fixed script. It reads the screen, clicks, types and checks the result.\nDoctor: checks the setup around it (model, keys, speech, microphone, this desktop).")
        .xalign(0.0)
        .wrap(true)
        .build();
    hint.add_css_class("check-detail");
    result.append(&hint);
    column.append(&result);

    let buttons = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(10)
        .build();
    let run = gtk::Button::builder().label("Run self-test").build();
    run.add_css_class("primary");
    let doctor = button("Run doctor");
    let copy = button("Copy report");
    copy.set_sensitive(false);
    buttons.append(&run);
    buttons.append(&doctor);
    buttons.append(&copy);
    column.append(&buttons);

    let last: Rc<std::cell::RefCell<String>> = Rc::default();
    for (b, command, busy, idle) in [
        (run.clone(), "demo", "Running …", "Run again"),
        (doctor.clone(), "doctor", "Checking …", "Run doctor"),
    ] {
        let (ctx, result, last, copy, other) = (
            ctx.clone(),
            result.clone(),
            last.clone(),
            copy.clone(),
            if command == "demo" {
                doctor.clone()
            } else {
                run.clone()
            },
        );
        b.connect_clicked(move |b| {
            b.set_sensitive(false);
            other.set_sensitive(false);
            b.set_label(busy);
            let mut cmd = parachute();
            cmd.args([command, "--json"]);
            let (ctx, result, last, copy, other, b) = (
                ctx.clone(),
                result.clone(),
                last.clone(),
                copy.clone(),
                other.clone(),
                b.clone(),
            );
            run_async(cmd, move |ok, text| {
                b.set_sensitive(true);
                other.set_sensitive(true);
                b.set_label(idle);
                last.replace(show_report(&result, command, ok, &text));
                copy.set_sensitive(true);
                let what = if command == "demo" { "Self-test" } else { "Doctor" };
                ctx.toast(&if ok {
                    format!("{what} passed")
                } else {
                    format!("{what} found problems")
                });
            });
        });
    }
    let ctx = ctx.clone();
    copy.connect_clicked(move |b| {
        b.clipboard().set_text(&last.borrow());
        ctx.toast("Report copied");
    });
    column.upcast()
}

/// Help and about: the docs, the files, the version.
pub fn about(ctx: &Rc<Ctx>, list: &gtk::ListBox) {
    let docs = action_row(
        "Documentation",
        "README, how it works, and the guide for setting Parachute up with an AI agent",
    );
    let open_docs = button("Open docs");
    docs.add_suffix(&open_docs);
    list.append(&docs);
    {
        let ctx = ctx.clone();
        open_docs.connect_clicked(move |_| {
            let uri = concat!(env!("CARGO_PKG_REPOSITORY"), "#readme");
            if gio::AppInfo::launch_default_for_uri(uri, gio::AppLaunchContext::NONE).is_err() {
                ctx.toast("No browser is set to open links");
            }
        });
    }

    let paths = ctx.cfg.borrow().paths.clone();
    let files = action_row("Settings file", &crate::form::short(&paths.config));
    let open = button("Open");
    files.add_suffix(&open);
    list.append(&files);
    {
        let (ctx, file) = (ctx.clone(), paths.config.clone());
        open.connect_clicked(move |_| {
            let uri = gio::File::for_path(&file).uri();
            if gio::AppInfo::launch_default_for_uri(&uri, gio::AppLaunchContext::NONE).is_err() {
                ctx.toast("No app is set to open .toml files");
            }
        });
    }
    list.append(&action_row(
        "Keys file",
        &format!(
            "{} · mode 0600, never printed in full",
            crate::form::short(&paths.secrets)
        ),
    ));
    list.append(&action_row(
        "From a terminal",
        "parachute config show · parachute config set KEY VALUE · parachute doctor · parachute demo",
    ));
    let version = action_row("Version", "Apache-2.0 · open source");
    let v = gtk::Label::new(Some(env!("CARGO_PKG_VERSION")));
    v.add_css_class("check-detail");
    version.add_suffix(&v);
    list.append(&version);
}

/// Remove terminal colour codes from command output.
fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            // Skip "[ ... letter".
            for d in chars.by_ref() {
                if d.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}
