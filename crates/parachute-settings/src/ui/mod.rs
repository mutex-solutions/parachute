//! The window: a sidebar of pages and, per page, cards of rows built from [`crate::form`].

mod extras;
mod icons;
mod keys;
mod launch;
mod meter;
mod paint;
mod rows;
mod selftest;
mod setup;

use crate::{css, form};
use adw::prelude::*;
use gtk::{gdk, gio, glib};
use parachute_config::{Config, Theme};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The widest a page's content gets: in a full-width tile a row's control stays near its text.
const PAGE_WIDTH: i32 = 860;

/// Re-reads one row from the settings.
type Refresher = Box<dyn Fn(&Config)>;

/// Opens a page by its id.
type Goto = Box<dyn Fn(&str)>;

/// Run after a theme change.
type Themed = Box<dyn Fn(&Theme)>;

/// What every row needs: the settings, the toast layer, and the list of functions that
/// re-read a row from the settings after the file changed on disk.
pub struct Ctx {
    pub cfg: RefCell<Config>,
    pub theme: RefCell<Theme>,
    toasts: adw::ToastOverlay,
    last_toast: RefCell<Option<adw::Toast>>,
    refreshers: RefCell<Vec<Refresher>>,
    /// True while rows are being filled from the file: their change handlers must not save.
    loading: Cell<bool>,
    /// The stamp of the files as we last wrote or read them.
    seen: Cell<u64>,
    theme_seen: Cell<u64>,
    provider: gtk::CssProvider,
    /// Widgets that paint with theme colours and must redraw after a theme switch.
    painted: RefCell<Vec<gtk::DrawingArea>>,
    /// Run after every theme change, for what is neither CSS nor a drawing area.
    themed: RefCell<Vec<Themed>>,
    /// Started with `--self-test`: the Self-test page runs as soon as it is built.
    pub autorun: Cell<bool>,
    /// Opens a page by its id; set once the sidebar exists.
    goto: RefCell<Option<Goto>>,
    /// The command line on the Self-test page.
    ran: RefCell<Option<gtk::Label>>,
    /// Where the keyboard starts, if a page asked for it while it was built.
    start: RefCell<Option<gtk::Widget>>,
}

impl Ctx {
    /// True while rows are being filled from the file.
    pub fn loading(&self) -> bool {
        self.loading.get()
    }

    /// Store a value and save. An empty value removes the key. Returns false (and says
    /// why in a toast) when the value does not fit.
    pub fn set(&self, path: &str, value: &str) -> bool {
        let changed = self.cfg.borrow().file_value(path).as_deref().unwrap_or("") != value.trim();
        let ok = self.store(path, value);
        if ok && changed && !self.loading.get() {
            self.toast("Saved");
        }
        ok
    }

    /// `set` without the word "Saved", for a page that says so itself.
    pub fn store(&self, path: &str, value: &str) -> bool {
        if self.loading.get() {
            return true;
        }
        let result = {
            let mut cfg = self.cfg.borrow_mut();
            if cfg.file_value(path).as_deref().unwrap_or("") == value.trim() {
                return true;
            }
            let r = if value.trim().is_empty() {
                cfg.unset(path)
            } else {
                cfg.set(path, value)
            };
            r.and_then(|()| cfg.save())
        };
        match result {
            Ok(()) => {
                self.seen.set(parachute_config::stamp(&self.cfg.borrow().paths));
                if path.starts_with("look.") {
                    self.retheme();
                }
                true
            }
            Err(e) => {
                self.toast(&format!("{e:#}"));
                false
            }
        }
    }

    /// Show a short message at the bottom; it replaces the one before.
    pub fn toast(&self, text: &str) {
        if let Some(old) = self.last_toast.take() {
            old.dismiss();
        }
        let toast = adw::Toast::builder().title(text).timeout(2).build();
        self.toasts.add_toast(toast.clone());
        self.last_toast.replace(Some(toast));
    }

    /// Register a function that re-reads a row from the settings.
    pub fn on_reload(&self, f: impl Fn(&Config) + 'static) {
        self.refreshers.borrow_mut().push(Box::new(f));
    }

    /// Fill every row from the settings.
    pub fn refresh_rows(&self) {
        self.loading.set(true);
        let cfg = self.cfg.borrow();
        for f in self.refreshers.borrow().iter() {
            f(&cfg);
        }
        drop(cfg);
        self.loading.set(false);
    }

    /// Register a widget that paints with theme colours.
    pub fn paints(&self, area: &gtk::DrawingArea) {
        self.painted.borrow_mut().push(area.clone());
    }

    /// True when the keyboard is in the field a page asked to start in.
    fn in_start_field(&self) -> bool {
        let start = self.start.borrow();
        let Some(field) = start.as_ref() else { return false };
        field
            .root()
            .and_then(|r| r.focus())
            .is_some_and(|f| f == *field || f.is_ancestor(field))
    }

    /// Open the page with this id.
    pub fn open_page(&self, id: &str) {
        if let Some(goto) = self.goto.borrow().as_ref() {
            goto(id);
        }
    }

    /// Run `f` now and after every theme change.
    pub fn on_theme(&self, f: impl Fn(&Theme) + 'static) {
        f(&self.theme.borrow());
        self.themed.borrow_mut().push(Box::new(f));
    }

    /// True when motion should be kept still.
    pub fn reduce_motion(&self) -> bool {
        match self.cfg.borrow().effective("look.reduce_motion").0.as_str() {
            "on" | "1" | "true" => true,
            "off" | "0" | "false" => false,
            _ => gtk::Settings::default().is_some_and(|s| !s.is_gtk_enable_animations()),
        }
    }

    /// Re-read the theme and restyle the window.
    pub fn retheme(&self) {
        let follow = self.cfg.borrow().effective("look.follow_theme").0;
        let follow = !matches!(follow.as_str(), "false" | "0");
        let theme = Theme::current(follow);
        adw::StyleManager::default().set_color_scheme(if theme.dark {
            adw::ColorScheme::ForceDark
        } else {
            adw::ColorScheme::ForceLight
        });
        let shape = css::Shape {
            rounding: hypr_rounding(theme.from_omarchy),
        };
        self.provider
            .load_from_string(&css::css(&theme, shape, self.reduce_motion()));
        self.theme.replace(theme);
        for area in self.painted.borrow().iter() {
            area.queue_draw();
        }
        let theme = self.theme.borrow();
        for f in self.themed.borrow().iter() {
            f(&theme);
        }
    }

    /// Once a second: pick up edits made elsewhere and theme switches.
    fn poll(&self) {
        let stamp = parachute_config::stamp(&self.cfg.borrow().paths);
        if stamp != self.seen.get() {
            self.seen.set(stamp);
            let paths = self.cfg.borrow().paths.clone();
            match Config::load_from(paths) {
                Ok(cfg) => {
                    self.cfg.replace(cfg);
                    self.refresh_rows();
                    self.retheme();
                }
                Err(e) => self.toast(&format!("{e:#}")),
            }
        }
        let theme_stamp = parachute_config::theme::stamp();
        if theme_stamp != self.theme_seen.get() {
            self.theme_seen.set(theme_stamp);
            self.retheme();
        }
    }
}

/// Hyprland's `decoration:rounding`, so cards have the corners the desktop has. Omarchy's
/// default is 0. Off Hyprland: 10.
fn hypr_rounding(omarchy: bool) -> u32 {
    let out = std::process::Command::new("hyprctl")
        .args(["-j", "getoption", "decoration:rounding"])
        .output();
    let text = out
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();
    text.split("\"int\":")
        .nth(1)
        .and_then(|t| t.trim().split(|c: char| !c.is_ascii_digit()).next()?.parse().ok())
        .unwrap_or(if omarchy { 0 } else { 10 })
}

/// The `parachute` command: `$PARACHUTE_BIN` when set (for tests), else the binary next to
/// this one, else the one on PATH.
pub fn parachute() -> std::process::Command {
    if let Some(bin) = std::env::var_os("PARACHUTE_BIN").filter(|b| !b.is_empty()) {
        return std::process::Command::new(bin);
    }
    let sibling = std::env::current_exe()
        .ok()
        .and_then(|p| Some(p.parent()?.join("parachute")));
    match sibling {
        Some(p) if p.is_file() => std::process::Command::new(p),
        _ => std::process::Command::new("parachute"),
    }
}

/// Run a command off the main thread and hand its exit status and output (stdout then
/// stderr) to `done` on the main thread.
pub fn run_async(mut cmd: std::process::Command, done: impl FnOnce(bool, String) + 'static) {
    glib::spawn_future_local(async move {
        let result = gio::spawn_blocking(move || {
            cmd.stdin(std::process::Stdio::null());
            match cmd.output() {
                Ok(o) => {
                    let mut text = String::from_utf8_lossy(&o.stdout).to_string();
                    let err = String::from_utf8_lossy(&o.stderr);
                    if !err.trim().is_empty() {
                        if !text.is_empty() && !text.ends_with('\n') {
                            text.push('\n');
                        }
                        text.push_str(&err);
                    }
                    (o.status.success(), text)
                }
                Err(e) => (false, format!("cannot run it: {e}")),
            }
        })
        .await;
        let (ok, text) = result.unwrap_or((false, "It stopped unexpectedly.".into()));
        done(ok, text);
    });
}

/// Start the application; returns when the window closes.
pub fn run(page: Option<String>, autorun: bool) -> std::process::ExitCode {
    let app = adw::Application::builder()
        .application_id("dev.parachute.Settings")
        .build();
    // `parachute settings --page X` while the window is open: this process hands the page
    // to that window and ends.
    let goto = gio::SimpleAction::new("page", Some(glib::VariantTy::STRING));
    {
        let app = app.downgrade();
        goto.connect_activate(move |_, id| {
            if let Some(w) = app.upgrade().and_then(|a| a.active_window()) {
                let _ = w.activate_action("win.page", id);
                w.present();
            }
        });
    }
    app.add_action(&goto);
    if app.register(gio::Cancellable::NONE).is_ok()
        && app.is_remote()
        && let Some(id) = &page
    {
        app.activate_action("page", Some(&id.to_variant()));
        // Runs as a second instance: it only raises the open window, then ends.
        app.run_with_args::<&str>(&[]);
        return std::process::ExitCode::SUCCESS;
    }
    app.connect_activate(move |app| {
        // A second `parachute settings` raises the window that is already open.
        if let Some(w) = app.active_window() {
            w.present();
            return;
        }
        match build(app, page.as_deref(), autorun) {
            Ok(window) => window.present(),
            Err(e) => {
                eprintln!("parachute-settings: {e:#}");
                app.quit();
            }
        }
    });
    app.run_with_args::<&str>(&[]).into()
}

fn build(
    app: &adw::Application,
    open: Option<&str>,
    autorun: bool,
) -> Result<adw::ApplicationWindow, String> {
    let paths = parachute_config::Paths::discover();
    // First run: write the documented templates so the files explain themselves.
    let _ = parachute_config::store::init(&paths);
    let cfg = Config::load_from(paths).map_err(|e| format!("{e:#}"))?;
    let display = gdk::Display::default().ok_or("no display")?;
    let provider = gtk::CssProvider::new();
    gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_USER);

    let toasts = adw::ToastOverlay::new();
    let ctx = Rc::new(Ctx {
        seen: Cell::new(parachute_config::stamp(&cfg.paths)),
        theme_seen: Cell::new(parachute_config::theme::stamp()),
        cfg: RefCell::new(cfg),
        theme: RefCell::new(Theme::builtin(true)),
        toasts: toasts.clone(),
        last_toast: RefCell::new(None),
        refreshers: RefCell::new(Vec::new()),
        loading: Cell::new(false),
        provider,
        painted: RefCell::new(Vec::new()),
        themed: RefCell::new(Vec::new()),
        autorun: Cell::new(autorun),
        goto: RefCell::new(None),
        ran: RefCell::new(None),
        start: RefCell::new(None),
    });
    ctx.retheme();

    let pages = form::pages();
    let stack = gtk::Stack::builder()
        .transition_type(gtk::StackTransitionType::Crossfade)
        .transition_duration(if ctx.reduce_motion() { 0 } else { 140 })
        .vexpand(true)
        .hexpand(true)
        .build();
    let nav = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::Single)
        .build();
    nav.add_css_class("nav");
    // What a narrow window leaves out: the sidebar is then a column of icons.
    let mut wide_only: Vec<gtk::Widget> = Vec::new();
    for page in &pages {
        stack.add_named(&build_page(&ctx, page), Some(page.id));
        let row = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(12)
            .margin_top(9)
            .margin_bottom(9)
            .margin_start(12)
            .margin_end(10)
            .build();
        let icon = gtk::Image::builder().pixel_size(16).build();
        let name = page.icon;
        {
            let icon = icon.clone();
            ctx.on_theme(move |theme| {
                icon.set_paintable(icons::texture(name, css::accent_text(theme)).as_ref());
            });
        }
        row.append(&icon);
        let label = gtk::Label::builder().label(page.title).xalign(0.0).build();
        row.append(&label);
        row.set_tooltip_text(Some(page.title));
        wide_only.push(label.upcast());
        nav.append(&row);
    }
    // Set while the window changes between its wide and narrow form.
    let hold = Rc::new(Cell::new(false));
    {
        let (stack, hold) = (stack.clone(), hold.clone());
        let ids: Vec<&'static str> = pages.iter().map(|p| p.id).collect();
        nav.connect_row_selected(move |_, row| {
            if hold.get() {
                return;
            }
            if let Some(id) = row.and_then(|r| ids.get(usize::try_from(r.index()).ok()?)) {
                stack.set_visible_child_name(id);
            }
        });
    }
    let first = open
        .and_then(|id| pages.iter().position(|p| p.id == id))
        .unwrap_or(0);
    nav.select_row(nav.row_at_index(i32::try_from(first).unwrap_or(0)).as_ref());
    {
        let nav = nav.clone();
        let ids: Vec<&'static str> = pages.iter().map(|p| p.id).collect();
        ctx.goto.replace(Some(Box::new(move |id| {
            let index = ids
                .iter()
                .position(|p| *p == id)
                .and_then(|i| i32::try_from(i).ok());
            if let Some(row) = index.and_then(|i| nav.row_at_index(i)) {
                nav.select_row(Some(&row));
            }
        })));
    }

    // Sidebar: the mark over drifting smoke, the pages, the version.
    let sidebar = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .width_request(232)
        .hexpand(false)
        .build();
    sidebar.add_css_class("sidebar-pane");
    let (brand, brand_name) = paint::brand(&ctx);
    wide_only.push(brand_name);
    sidebar.append(&brand);
    let nav_scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&nav)
        .build();
    sidebar.append(&nav_scroll);
    let foot = gtk::Label::builder()
        // One short line under the icons' column that fits in a monospace font too; the
        // version is this crate's (the workspace version), never a constant kept by hand.
        .label(format!("{} · Saved automatically", env!("CARGO_PKG_VERSION")))
        .tooltip_text(
            "Settings are saved as you change them. A running assistant uses them the next time it starts.",
        )
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .margin_start(22)
        .margin_end(12)
        .margin_bottom(14)
        .margin_top(8)
        .build();
    foot.add_css_class("foot");
    sidebar.append(&foot);
    wide_only.push(foot.upcast());

    // Content: window controls on top of the page.
    // No header bar: on Hyprland the compositor draws the border and there are no window
    // buttons. Elsewhere a slim one keeps the window movable and closable.
    let content = adw::ToolbarView::new();
    let hyprland = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some()
        || std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.to_lowercase().contains("hyprland"));
    if !hyprland {
        content.add_top_bar(&adw::HeaderBar::builder().show_title(false).build());
    }
    content.set_content(Some(&stack));
    content.add_css_class("content-pane");
    content.set_hexpand(true);

    let body = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .build();
    body.append(&sidebar);
    body.append(&content);
    toasts.set_child(Some(&body));

    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Parachute Settings")
        .default_width(940)
        .default_height(760)
        .width_request(620)
        .height_request(480)
        .content(&toasts)
        .build();
    window.add_css_class("parachute");
    // Half a screen: the words and fields of the page get the room of the sidebar's names.
    let narrow = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
        adw::BreakpointConditionLengthType::MaxWidth,
        820.0,
        adw::LengthUnit::Px,
    ));
    narrow.add_setter(&sidebar, "width-request", Some(&60i32.to_value()));
    for w in &wide_only {
        narrow.add_setter(w, "visible", Some(&false.to_value()));
    }
    // GTK moves the keyboard focus when the form changes, and the selected page with it to
    // the next one: keep the page that is open.
    let keep = {
        let (nav, hold, ctx) = (nav.clone(), hold.clone(), Rc::downgrade(&ctx));
        let (stack, window) = (stack.clone(), window.downgrade());
        move |_: &adw::Breakpoint| {
            if hold.replace(true) {
                return;
            }
            let (nav, hold, ctx, stack) = (nav.clone(), hold.clone(), ctx.clone(), stack.clone());
            // Someone typing in the page stays there.
            let field = window
                .upgrade()
                .and_then(|w| gtk::prelude::GtkWindowExt::focus(&w))
                .filter(|f| f.is_ancestor(&stack));
            glib::timeout_add_local_once(std::time::Duration::from_millis(120), move || {
                if let (Some(ctx), Some(page)) = (ctx.upgrade(), stack.visible_child_name()) {
                    ctx.open_page(&page);
                }
                hold.set(false);
                let started = ctx.upgrade().is_some_and(|ctx| ctx.in_start_field());
                if let Some(field) = field {
                    if !field.has_focus() {
                        field.grab_focus();
                    }
                } else if started {
                    // A window that opens narrow: the page has just put the keyboard there.
                } else if let Some(row) = nav.selected_row() {
                    row.grab_focus();
                }
            });
        }
    };
    narrow.connect_apply(keep.clone());
    narrow.connect_unapply(keep);
    window.add_breakpoint(narrow);
    let goto = gio::SimpleAction::new("page", Some(glib::VariantTy::STRING));
    {
        let ctx = Rc::downgrade(&ctx);
        goto.connect_activate(move |_, id| {
            if let (Some(ctx), Some(id)) = (ctx.upgrade(), id.and_then(glib::Variant::str)) {
                ctx.open_page(id);
            }
        });
    }
    window.add_action(&goto);
    // The keyboard starts in the field a page asked for (the empty key on Setup), or else
    // on the list of pages: not in the page's first field, whose text would be selected.
    {
        let (nav, ctx) = (nav.clone(), Rc::downgrade(&ctx));
        window.connect_map(move |window| {
            let (nav, ctx, window) = (nav.clone(), ctx.clone(), window.clone());
            // After GTK has picked its own first focus (a moment after the window shows).
            glib::timeout_add_local_once(std::time::Duration::from_millis(200), move || {
                let Some(row) = nav.selected_row() else { return };
                let before = gtk::prelude::GtkWindowExt::focus(&window);
                let wanted = ctx.upgrade().and_then(|ctx| ctx.start.borrow().clone());
                match wanted.filter(gtk::prelude::WidgetExt::is_mapped) {
                    Some(field) => field.grab_focus(),
                    None => row.grab_focus(),
                };
                // The field that had the focus keeps no selection behind.
                let field = before.and_then(|w| w.ancestor(gtk::Editable::static_type()));
                if let Some(field) = field.and_then(|w| w.downcast::<gtk::Editable>().ok()) {
                    field.select_region(0, 0);
                }
            });
        });
    }

    // Esc and Ctrl+W close the window, like a dialog.
    let keys = gtk::EventControllerKey::new();
    {
        let window = window.clone();
        keys.connect_key_pressed(move |_, key, _, mods| {
            let close = key == gdk::Key::Escape
                || (key == gdk::Key::w && mods.contains(gdk::ModifierType::CONTROL_MASK));
            if close {
                window.close();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
    }
    window.add_controller(keys);

    ctx.refresh_rows();
    {
        let ctx = Rc::downgrade(&ctx);
        glib::timeout_add_seconds_local(1, move || match ctx.upgrade() {
            Some(ctx) => {
                ctx.poll();
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
    }
    // Keep the context alive as long as the window.
    window.connect_destroy(move |_| {
        let _ = &ctx;
    });
    Ok(window)
}

/// One page: the title, a muted sentence, then flat rows separated by hairlines.
fn build_page(ctx: &Rc<Ctx>, page: &form::Page) -> gtk::Widget {
    if page.id == "setup" {
        return setup::page(ctx);
    }
    let column = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(18)
        .margin_top(30)
        .margin_bottom(30)
        .margin_start(32)
        .margin_end(32)
        .build();
    let head = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .build();
    let title = gtk::Label::builder().label(page.title).xalign(0.0).build();
    title.add_css_class("page-title");
    head.append(&title);
    let help = gtk::Label::builder()
        .label(form::plain(page.help))
        .xalign(0.0)
        .wrap(true)
        .build();
    help.add_css_class("page-help");
    head.append(&help);
    column.append(&head);

    for group in &page.groups {
        let boxed = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .build();
        if !group.title.is_empty() {
            let t = gtk::Label::builder()
                .label(group.title)
                .xalign(0.0)
                .margin_top(8)
                .build();
            t.add_css_class("group-title");
            boxed.append(&t);
        }
        if !group.help.is_empty() {
            let h = gtk::Label::builder()
                .label(group.help)
                .xalign(0.0)
                .wrap(true)
                .build();
            h.add_css_class("page-help");
            boxed.append(&h);
        }
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .build();
        list.add_css_class("flat");
        if group.extra == Some(form::Extra::MicList) {
            list.append(&extras::mic_list(ctx));
        }
        // The key page draws its own rows.
        let own = group.extra == Some(form::Extra::Bindings);
        for row in group.rows.iter().filter(|_| !own) {
            list.append(&rows::build(ctx, row));
        }
        match group.extra {
            Some(form::Extra::MicList | form::Extra::MicMeter) => list.append(&meter::row(ctx)),
            Some(form::Extra::Bindings) => boxed.append(&keys::page(ctx)),
            Some(form::Extra::About) => extras::about(ctx, &list),
            Some(form::Extra::SmokePreview) => boxed.append(&paint::preview(ctx)),
            Some(form::Extra::SelfTest) => boxed.append(&selftest::page(ctx)),
            Some(form::Extra::Launch) => boxed.append(&launch::editor(ctx)),
            None => {}
        }
        if list.first_child().is_some() {
            boxed.append(&list);
        }
        column.append(&boxed);
    }
    if let Some(line) = terminal_line(ctx, page.id) {
        column.append(&line);
    }
    let clamp = adw::Clamp::builder()
        .maximum_size(PAGE_WIDTH)
        .tightening_threshold(PAGE_WIDTH)
        .child(&column)
        .build();
    gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&clamp)
        .build()
        .upcast()
}

/// Lines a menu's list up with the button's right edge, where the page's column ends.
pub(super) fn align_list(drop: &gtk::DropDown) {
    if let Some(list) = drop.last_child().and_downcast::<gtk::Popover>() {
        list.set_halign(gtk::Align::End);
    }
}

/// "In a terminal", the command in its own box, and a button that copies it.
fn terminal_line(ctx: &Rc<Ctx>, id: &'static str) -> Option<gtk::Widget> {
    let command = move |cfg: &parachute_config::Config| {
        let pages = form::pages();
        form::cli_hint(pages.iter().find(|p| p.id == id)?, cfg)
    };
    let first = command(&ctx.cfg.borrow())?;
    let line = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(10)
        .margin_top(6)
        .build();
    let lead = gtk::Label::new(Some("In a terminal"));
    lead.add_css_class("also");
    line.append(&lead);
    let code = gtk::Label::builder()
        .label(&first)
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .selectable(true)
        .build();
    code.add_css_class("command");
    line.append(&code);
    let copy = gtk::Button::builder().label("Copy").build();
    copy.add_css_class("quiet");
    copy.set_tooltip_text(Some("Copy the command"));
    line.append(&copy);
    if id == "selftest" {
        // The page shows the command of what ran last.
        ctx.ran.replace(Some(code.clone()));
    } else {
        let code = code.clone();
        ctx.on_reload(move |cfg| {
            if let Some(now) = command(cfg) {
                code.set_label(&now);
            }
        });
    }
    let ctx = ctx.clone();
    copy.connect_clicked(move |b| {
        b.clipboard().set_text(&code.label());
        ctx.toast("Command copied");
    });
    Some(line.upcast())
}
