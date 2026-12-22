//! The Self-test page: the self-test, the setup check and the pill preview, one row each,
//! and under them the result of the last run. The self-test's steps appear one by one while
//! it runs.

use super::extras::{action_row, button};
use super::{Ctx, parachute, run_async};
use crate::report::{self, Check, Status};
use adw::prelude::*;
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::io::BufRead;
use std::rc::Rc;

/// Runs a command and calls `on_line` for each line of its output, then `done` with
/// whether it succeeded and what it wrote to stderr; both on the main thread.
fn stream(
    mut cmd: std::process::Command,
    mut on_line: impl FnMut(String) + 'static,
    done: impl FnOnce(bool, String) + 'static,
) {
    enum Msg {
        Line(String),
        End(bool, String),
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        cmd.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null());
        let end = match cmd.spawn() {
            Ok(mut child) => {
                if let Some(out) = child.stdout.take() {
                    for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                        let _ = tx.send(Msg::Line(line));
                    }
                }
                Msg::End(child.wait().is_ok_and(|s| s.success()), String::new())
            }
            Err(e) => Msg::End(false, format!("The parachute command did not start: {e}.")),
        };
        let _ = tx.send(end);
    });
    let mut done = Some(done);
    glib::timeout_add_local(std::time::Duration::from_millis(40), move || {
        loop {
            match rx.try_recv() {
                Ok(Msg::Line(l)) => on_line(l),
                Ok(Msg::End(ok, err)) => {
                    if let Some(done) = done.take() {
                        done(ok, err);
                    }
                    return glib::ControlFlow::Break;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return glib::ControlFlow::Continue,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    if let Some(done) = done.take() {
                        done(false, "The command ended without a result.".into());
                    }
                    return glib::ControlFlow::Break;
                }
            }
        }
    });
}

/// The result area: a headline with "Copy report", then one row per check.
struct Results {
    area: gtk::Box,
    headline: gtk::Label,
    copy: gtk::Button,
    rows: gtk::ListBox,
    text: RefCell<String>,
}

impl Results {
    fn new() -> Rc<Self> {
        let area = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .margin_top(14)
            .visible(false)
            .build();
        let top = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(12)
            .build();
        let headline = gtk::Label::builder().xalign(0.0).hexpand(true).wrap(true).build();
        headline.add_css_class("result-line");
        let copy = button("Copy report");
        top.append(&headline);
        top.append(&copy);
        area.append(&top);
        let rows = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .build();
        rows.add_css_class("flat");
        rows.add_css_class("checks");
        area.append(&rows);
        Rc::new(Self {
            area,
            headline,
            copy,
            rows,
            text: RefCell::default(),
        })
    }

    fn say(&self, text: &str, class: &str) {
        for c in ["good", "warn", "bad"] {
            self.headline.remove_css_class(c);
        }
        if !class.is_empty() {
            self.headline.add_css_class(class);
        }
        self.headline.set_label(text);
    }

    /// Empty the list and say what is running.
    fn start(&self, ctx: &Ctx, text: &str, command: &str) {
        if let Some(line) = ctx.ran.borrow().as_ref() {
            line.set_label(&format!("parachute {command}"));
        }
        self.rows.remove_all();
        self.copy.set_visible(false);
        self.say(text, "");
        self.area.set_visible(true);
    }

    /// Show a check that runs now, in place of nothing or of an earlier one.
    fn running(&self, name: &str, what: &str) {
        let spinner = gtk::Spinner::builder().spinning(true).build();
        self.rows
            .append(&line(spinner.upcast_ref(), name, what, None, None));
    }

    /// Replace the last row (the running one) with its result, or add it.
    fn finished(&self, ctx: &Rc<Ctx>, check: &Check, replace: bool) {
        if replace && let Some(last) = self.rows.last_child() {
            self.rows.remove(&last);
        }
        let mark = gtk::Label::new(Some(check.status.mark()));
        mark.add_css_class("check-mark");
        mark.add_css_class(check.status.class());
        // Where this window can put it right, a button goes there.
        let fix = (check.status != Status::Ok)
            .then(|| report::page_for(&check.id, &check.detail))
            .flatten()
            .map(|(page, label)| {
                let b = button(label);
                let ctx = ctx.clone();
                b.connect_clicked(move |_| ctx.open_page(page));
                b
            });
        let mut text = check.detail.clone();
        if let (None, Some(how)) = (&fix, &check.fix) {
            text.push_str(&format!("\n{how}"));
        }
        if fix.is_some() {
            // The button beside it says where.
            text = text.replace(" in Settings → Setup", "");
        }
        let more = check.note.clone();
        self.rows.append(&line(
            mark.upcast_ref(),
            &check.name,
            &text,
            fix.as_ref(),
            more.as_deref(),
        ));
    }

    /// The headline and the text for "Copy report".
    fn end(&self, ctx: &Ctx, command: &str, checks: &[Check], seconds: f64) {
        let headline = report::headline(checks, seconds);
        let class = if !report::passed(checks) {
            ""
        } else if checks.iter().any(|c| c.status == Status::Warn) {
            "warn"
        } else {
            "good"
        };
        self.say(&headline, class);
        // Only what is wrong is red.
        let bad = format!(
            "{} to fix",
            checks.iter().filter(|c| c.status == Status::Fail).count()
        );
        if class.is_empty() {
            let red = ctx.theme.borrow().red.hex();
            self.headline
                .set_markup(&headline.replace(&bad, &format!("<span foreground=\"{red}\">{bad}</span>")));
        }
        self.text.replace(format!(
            "$ parachute {command}\n{headline}\n{}",
            report::text(checks)
        ));
        self.copy.set_visible(true);
    }
}

/// One line of a report: mark, name, text and, at the end, a button.
fn line(
    mark: &gtk::Widget,
    name: &str,
    text: &str,
    end: Option<&gtk::Button>,
    more: Option<&str>,
) -> gtk::ListBoxRow {
    let row = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(12)
        .build();
    mark.set_size_request(18, 18);
    mark.set_valign(gtk::Align::Start);
    row.append(mark);
    let title = gtk::Label::builder()
        .label(name)
        .xalign(0.0)
        .yalign(0.0)
        .width_request(140)
        .build();
    title.add_css_class("check-name");
    row.append(&title);
    let detail = gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .yalign(0.0)
        .hexpand(true)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .selectable(text.contains('\n'))
        .tooltip_text(more.unwrap_or_default())
        .build();
    detail.add_css_class("check-detail");
    row.append(&detail);
    if let Some(b) = end {
        b.set_valign(gtk::Align::Center);
        row.append(b);
    }
    gtk::ListBoxRow::builder()
        .child(&row)
        .activatable(false)
        .focusable(false)
        .build()
}

/// The page's content.
pub fn page(ctx: &Rc<Ctx>) -> gtk::Widget {
    let column = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .build();
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .build();
    list.add_css_class("flat");
    let row = |title: &str, what: &str, label: &str| {
        let r = action_row(title, what);
        let b = button(label);
        r.add_suffix(&b);
        list.append(&r);
        b
    };
    let run = row(
        "Self-test",
        "Runs a command, opens an app, types and speaks. Do not type for 5 s.",
        "Run",
    );
    run.remove_css_class("flat-line");
    run.add_css_class("primary");
    let check = row(
        "Setup check",
        "Finds what is missing on this computer and says how to fix it.",
        "Check",
    );
    let pill = row(
        "Pill preview",
        "Plays every state of the pill at the top of the screen.",
        "Play",
    );
    column.append(&list);
    let results = Results::new();
    column.append(&results.area);

    {
        let (ctx, results, check) = (ctx.clone(), results.clone(), check.clone());
        run.connect_clicked(move |b| {
            b.set_sensitive(false);
            check.set_sensitive(false);
            results.start(&ctx, "Running the self-test…", "demo");
            let started = std::time::Instant::now();
            let mut cmd = parachute();
            cmd.args(["demo", "--json", "--progress"]);
            let checks: Rc<RefCell<Vec<Check>>> = Rc::default();
            let pending = Rc::new(Cell::new(false));
            let on_line = {
                let (ctx, results, checks, pending) =
                    (ctx.clone(), results.clone(), checks.clone(), pending.clone());
                move |text: String| match report::progress(&text) {
                    Some(report::Progress::Running { name, what }) => {
                        results.running(&name, &what);
                        pending.set(true);
                    }
                    Some(report::Progress::Finished(check)) => {
                        results.finished(&ctx, &check, pending.replace(false));
                        checks.borrow_mut().push(check);
                    }
                    None => {}
                }
            };
            let (ctx, b, check, results) = (ctx.clone(), b.clone(), check.clone(), results.clone());
            stream(cmd, on_line, move |_, err| {
                b.set_sensitive(true);
                check.set_sensitive(true);
                let checks = checks.borrow();
                if checks.is_empty() {
                    results.say(
                        if err.is_empty() {
                            "The self-test ended without a result."
                        } else {
                            &err
                        },
                        "bad",
                    );
                    return;
                }
                results.end(&ctx, "demo", &checks, started.elapsed().as_secs_f64());
            });
        });
    }
    {
        let (ctx, results, run) = (ctx.clone(), results.clone(), run.clone());
        check.connect_clicked(move |b| {
            b.set_sensitive(false);
            run.set_sensitive(false);
            results.start(&ctx, "Checking the setup…", "doctor");
            let started = std::time::Instant::now();
            let mut cmd = parachute();
            cmd.args(["doctor", "--json"]);
            let (ctx, results, run, b) = (ctx.clone(), results.clone(), run.clone(), b.clone());
            run_async(cmd, move |_, text| {
                b.set_sensitive(true);
                run.set_sensitive(true);
                match report::parse(&text) {
                    Some(checks) => {
                        for c in &checks {
                            results.finished(&ctx, c, false);
                        }
                        results.end(&ctx, "doctor", &checks, started.elapsed().as_secs_f64());
                    }
                    None => results.say("The setup check did not start. Is parachute installed?", "bad"),
                }
            });
        });
    }
    {
        // The pill plays every state by itself: no model, no microphone.
        let ctx = ctx.clone();
        pill.connect_clicked(move |b| {
            b.set_sensitive(false);
            b.set_label("Playing…");
            let mut cmd = parachute();
            cmd.args(["overlay", "--demo"]);
            let (ctx, b) = (ctx.clone(), b.clone());
            run_async(cmd, move |ok, _| {
                b.set_sensitive(true);
                b.set_label("Play");
                if !ok {
                    ctx.toast("The preview could not start on this desktop");
                }
            });
        });
    }
    {
        let (ctx, results2) = (ctx.clone(), results.clone());
        results.copy.connect_clicked(move |b| {
            b.clipboard().set_text(&results2.text.borrow());
            ctx.toast("Report copied");
        });
    }
    if ctx.autorun.replace(false) {
        glib::timeout_add_local_once(std::time::Duration::from_millis(500), move || {
            run.emit_clicked();
        });
    }
    column.upcast()
}
