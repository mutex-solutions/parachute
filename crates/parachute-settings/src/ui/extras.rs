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
        let plan = match probe::plan(&ctx.cfg.borrow()) {
            Ok(p) => p,
            Err(e) => return set_result(&row2, "result-bad", &format!("✗  {e}")),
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

/// One line of the key list: what it does, when, and which setting holds the key (`None`
/// for keys that are fixed).
struct Shortcut {
    title: &'static str,
    when: &'static str,
    key: Option<&'static str>,
    fixed: &'static str,
}

const SHORTCUTS: &[Shortcut] = &[
    Shortcut {
        title: "Talk to Parachute",
        when: "opens or closes the assistant",
        key: Some("keys.toggle"),
        fixed: "",
    },
    Shortcut {
        title: "Stop",
        when: "stops the work, the assistant stays open · while it works plain Esc stops too, and Esc again within 2.5 s closes it",
        key: Some("keys.stop"),
        fixed: "",
    },
    Shortcut {
        title: "Hold to talk",
        when: "hold, speak, let go",
        key: Some("keys.hold"),
        fixed: "",
    },
    Shortcut {
        title: "Start the plan / cancel",
        when: "only while it shows a plan · Enter never approves an action",
        key: None,
        fixed: "RETURN / ESCAPE",
    },
    Shortcut {
        title: "Refuse an action",
        when: "while it asks · to approve, click the named button",
        key: None,
        fixed: "ESCAPE",
    },
];

fn keycap_box(keys: &str) -> gtk::Box {
    let caps = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(5)
        .halign(gtk::Align::End)
        .build();
    for (i, group) in keys.split('/').enumerate() {
        if i > 0 {
            let or = gtk::Label::new(Some("or"));
            or.add_css_class("check-detail");
            caps.append(&or);
        }
        for cap in crate::form::keycaps(group) {
            let l = gtk::Label::new(Some(&cap));
            l.add_css_class("keycap");
            caps.append(&l);
        }
    }
    caps
}

/// Fill the key list from the settings and the bindings file. Returns the actions whose
/// key is set but not written to Hyprland yet, by the first word of their title ("Talk").
fn fill_shortcuts(list: &gtk::Box, cfg: &parachute_config::Config) -> Vec<&'static str> {
    while let Some(child) = list.first_child() {
        list.remove(&child);
    }
    // Without the comment lines: the file's header shows an example key.
    let written: String = std::fs::read_to_string(bindings_file())
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.trim_start().starts_with("--"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut missing = Vec::new();
    for s in SHORTCUTS {
        let line = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(16)
            .build();
        line.add_css_class("krow");
        let text = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(3)
            .hexpand(true)
            .valign(gtk::Align::Center)
            .build();
        let title = gtk::Label::builder()
            .label(s.title)
            .xalign(0.0)
            .wrap(true)
            .build();
        title.add_css_class("krow-title");
        text.append(&title);
        let when = match s.key {
            Some(key) => format!("{key} · {}", s.when),
            None => s.when.to_string(),
        };
        let when = gtk::Label::builder().label(&when).xalign(0.0).wrap(true).build();
        when.add_css_class("check-detail");
        text.append(&when);
        line.append(&text);

        let side = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(5)
            .valign(gtk::Align::Center)
            .build();
        let keys = s.key.map_or_else(|| s.fixed.to_string(), |k| cfg.get(k));
        if keys.trim().is_empty() {
            let none = gtk::Label::builder()
                .label("no key")
                .halign(gtk::Align::End)
                .build();
            none.add_css_class("keycap");
            none.add_css_class("unset");
            side.append(&none);
        } else {
            let caps = keycap_box(&keys);
            // Keycaps stay dim until Hyprland has the binding.
            if s.key.is_some() && !written.contains(&format!("\"{}\"", keys.trim())) {
                missing.push(s.title.split(' ').next().unwrap_or(s.title));
                let mut cap = caps.first_child();
                while let Some(c) = cap {
                    c.add_css_class("dim");
                    cap = c.next_sibling();
                }
                caps.set_tooltip_text(Some("Chosen here, but not written to Hyprland yet"));
                side.append(&caps);
                let note = gtk::Label::builder()
                    .label("not written yet")
                    .halign(gtk::Align::End)
                    .build();
                note.add_css_class("warn-line");
                side.append(&note);
            } else {
                side.append(&caps);
            }
        }
        line.append(&side);
        list.append(&line);
    }
    missing
}

/// The keys as keycaps, one row per action. When keys are not written yet, a notice bar on
/// top names them and holds the button that writes them.
pub fn bindings(ctx: &Rc<Ctx>) -> gtk::Widget {
    let column = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(14)
        .build();
    let notice = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(12)
        .build();
    notice.add_css_class("notice");
    let notice_text = gtk::Label::builder().xalign(0.0).hexpand(true).wrap(true).build();
    notice.append(&notice_text);
    let write = gtk::Button::builder().label("Write missing bindings").build();
    write.add_css_class("primary");
    notice.append(&write);
    column.append(&notice);
    // A key that Hyprland already binds to something else: said here, before anything is
    // written. The way out is another key (below) or writing anyway.
    let clash = gtk::Label::builder()
        .xalign(0.0)
        .wrap(true)
        .visible(false)
        .build();
    clash.add_css_class("notice");
    clash.add_css_class("clash");
    column.append(&clash);
    let list = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .build();
    column.append(&list);
    let buttons = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(10)
        .build();
    let again = button("Write bindings again");
    let open = button("Open bindings file");
    buttons.append(&again);
    buttons.append(&open);
    column.append(&buttons);

    // The clashes found last, as one sentence each (empty: none).
    let clashes: Rc<std::cell::RefCell<Vec<String>>> = Rc::default();
    let refresh: Rc<dyn Fn(&parachute_config::Config)> = {
        let (list, notice, again, write) = (list.clone(), notice.clone(), again.clone(), write.clone());
        let (clash, clashes) = (clash.clone(), clashes.clone());
        Rc::new(move |cfg| {
            let missing = fill_shortcuts(&list, cfg);
            notice_text.set_label(&match missing.as_slice() {
                [one] => format!("⚠  {one} is not written to Hyprland yet"),
                [first @ .., last] => {
                    format!(
                        "⚠  {} and {last} are not written to Hyprland yet",
                        first.join(", ")
                    )
                }
                [] => String::new(),
            });
            notice.set_visible(!missing.is_empty());
            again.set_visible(missing.is_empty());
            // Ask Hyprland (through `parachute setup conflicts`) whether a key is taken.
            let mut cmd = parachute();
            cmd.args(["setup", "conflicts"]);
            let (clash, clashes) = (clash.clone(), clashes.clone());
            let (write, again) = (write.clone(), again.clone());
            run_async(cmd, move |ok, text| {
                let found = if ok {
                    crate::form::conflict_lines(&text)
                } else {
                    Vec::new()
                };
                clash.set_label(&format!(
                    "⚠  {}\nHyprland would run both. Pick another key below, or write anyway.",
                    found.join("\n    ")
                ));
                clash.set_visible(!found.is_empty());
                let taken = !found.is_empty();
                write.set_label(if taken {
                    "Write anyway"
                } else {
                    "Write missing bindings"
                });
                again.set_label(if taken {
                    "Write bindings again anyway"
                } else {
                    "Write bindings again"
                });
                *clashes.borrow_mut() = found;
            });
        })
    };
    refresh(&ctx.cfg.borrow());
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
            let (ctx, refresh, b) = (ctx.clone(), refresh.clone(), b.clone());
            let clashes = clashes.clone();
            run_async(cmd, move |ok, text| {
                b.set_sensitive(true);
                let taken = clashes.borrow().first().cloned();
                refresh(&ctx.cfg.borrow());
                if ok {
                    match taken {
                        Some(t) => ctx.toast(&format!("Written, but {t}: both will run")),
                        None => ctx.toast("Key bindings written"),
                    }
                } else {
                    let last = text
                        .lines()
                        .rev()
                        .find(|l| !l.trim().is_empty())
                        .unwrap_or("it failed");
                    ctx.toast(&format!("Not written: {last}"));
                }
            });
        });
    }
    {
        let ctx = ctx.clone();
        open.connect_clicked(move |_| {
            let file = bindings_file();
            if !file.is_file() {
                ctx.toast("There is no bindings file yet. Write the bindings first.");
                return;
            }
            let uri = gio::File::for_path(&file).uri();
            if gio::AppInfo::launch_default_for_uri(&uri, gio::AppLaunchContext::NONE).is_err() {
                ctx.toast(&format!("No app opens {}", crate::form::short(&file)));
            }
        });
    }
    column.upcast()
}

/// Show the outcome of `parachute demo|doctor --json`: a boxed result line, then one row per
/// check (mark, name, short result; the whole detail is in the tooltip). Plain text when
/// the output is not a report. Returns the text for "Copy report".
fn show_report(
    ctx: &Rc<Ctx>,
    into: &gtk::Box,
    command: &str,
    ok: bool,
    output: &str,
    seconds: f64,
) -> String {
    while let Some(child) = into.first_child() {
        into.remove(&child);
    }
    into.set_visible(true);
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
    let headline = report::headline(&checks, seconds);
    let top = gtk::Label::builder().label(&headline).xalign(0.0).build();
    top.add_css_class("result-box");
    // Green only when everything passed; yellow with a skip or a warning; red with a failure.
    if !report::passed(&checks) {
        top.add_css_class("bad");
    } else if !report::all_ok(&checks) {
        top.add_css_class("warn");
    }
    into.append(&top);
    let grid = gtk::Grid::builder()
        .column_spacing(14)
        .row_spacing(9)
        .margin_top(6)
        .build();
    for (i, check) in checks.iter().enumerate() {
        let row = i32::try_from(i).unwrap_or(0);
        let mark = gtk::Label::builder()
            .label(check.status.mark())
            .xalign(0.0)
            .build();
        mark.add_css_class(check.status.class());
        let name = gtk::Label::builder()
            .label(&check.name)
            .xalign(0.0)
            .width_request(150)
            .build();
        name.add_css_class("check-name");
        let mut full = check.detail.clone();
        if let Some(fix) = &check.fix {
            full.push_str(&format!("\n→ {fix}"));
        }
        let fine = check.status == report::Status::Ok;
        // A passed check is one short text, shown whole (the report's full wording is in the
        // tooltip); a problem people meet often is one plain sentence; anything else is
        // shown in full. Where the window can fix it, a button goes there.
        let detail = gtk::Label::builder().xalign(0.0).hexpand(true).build();
        if fine {
            detail.set_label(&report::short(check));
            detail.set_wrap(true);
            detail.set_wrap_mode(gtk::pango::WrapMode::WordChar);
            detail.set_tooltip_text(Some(&full));
        } else if let Some(lead) = report::lead(check) {
            detail.set_label(lead);
            detail.set_wrap(true);
            detail.set_tooltip_text(Some(&full));
        } else {
            detail.set_label(&full);
            detail.set_wrap(true);
            detail.set_selectable(true);
        }
        detail.add_css_class("check-detail");
        // All three start on the row's first line, also beside a button.
        detail.set_yalign(0.0);
        mark.set_yalign(0.0);
        name.set_yalign(0.0);
        grid.attach(&mark, 0, row, 1, 1);
        grid.attach(&name, 1, row, 1, 1);
        // The text has the row to itself unless a button stands at its end.
        let with_button = !fine && check.name.to_lowercase().contains("voice");
        grid.attach(&detail, 2, row, if with_button { 1 } else { 2 }, 1);
        if with_button {
            let setup = button("Set up voice");
            setup.set_valign(gtk::Align::Start);
            let ctx = ctx.clone();
            setup.connect_clicked(move |_| ctx.open_page("voice"));
            grid.attach(&setup, 3, row, 1, 1);
        }
    }
    into.append(&grid);
    format!("$ parachute {command}\n{headline}\n{}", report::text(&checks))
}

/// The self-test: the result, then "Run self-test", "Play pill demo", "Run doctor" and
/// "Copy report".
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
    // Empty until a run: the page's first paragraph already says what the buttons do.
    result.set_visible(false);
    column.append(&result);

    // The buttons wrap onto a second line in a narrow window (a half-width tile).
    let buttons = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .column_spacing(10)
        .row_spacing(8)
        .min_children_per_line(1)
        .max_children_per_line(4)
        .halign(gtk::Align::Start)
        .build();
    buttons.add_css_class("button-flow");
    let run = gtk::Button::builder().label("Run self-test").build();
    run.add_css_class("primary");
    let pill = button("Play pill demo");
    let doctor = button("Run doctor");
    let copy = button("Copy report");
    copy.set_sensitive(false);
    for b in [&run, &pill, &doctor, &copy] {
        // Tab goes to the button, not to the cell around it.
        let cell = gtk::FlowBoxChild::builder().focusable(false).child(b).build();
        buttons.append(&cell);
    }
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
            let started = std::time::Instant::now();
            run_async(cmd, move |ok, text| {
                b.set_sensitive(true);
                other.set_sensitive(true);
                b.set_label(idle);
                let seconds = started.elapsed().as_secs_f64();
                last.replace(show_report(&ctx, &result, command, ok, &text, seconds));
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
    {
        // The pill plays every state by itself: no model, no microphone.
        let ctx = ctx.clone();
        pill.connect_clicked(move |b| {
            b.set_sensitive(false);
            let mut cmd = parachute();
            cmd.args(["overlay", "--demo"]);
            let (ctx, b) = (ctx.clone(), b.clone());
            run_async(cmd, move |ok, text| {
                b.set_sensitive(true);
                if text.contains("unrecognized subcommand") {
                    ctx.toast("This build of parachute has no on-screen pill yet");
                } else if !ok {
                    ctx.toast("The pill demo could not run here");
                }
            });
        });
    }
    if ctx.autorun.replace(false) {
        let run = run.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(500), move || {
            run.emit_clicked();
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
