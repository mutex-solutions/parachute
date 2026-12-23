//! The setup page: model, voice in, voice out and the done-checker on one screen, with
//! "Save and test" at the bottom. What to show and what it means is in [`crate::setup`].

use super::{Ctx, parachute, run_async};
use crate::probe;
use crate::setup::{self, Choice, Endpoint, Provider};
use adw::prelude::*;
use gtk::{gio, glib};
use parachute_config::Config;
use parachute_config::speech::Places;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

/// How long typing must pause before a field is saved and the models are asked for.
const PAUSE: Duration = Duration::from_millis(700);

/// The line next to the button before a test.
const BEFORE: &str = "Tries every section with one tiny request.";

/// Shows what the settings mean in one control.
type Show = Rc<dyn Fn(&Config)>;

/// Saves a field at once instead of after [`PAUSE`].
type Flush = Box<dyn Fn()>;

struct Page {
    ctx: Rc<Ctx>,
    provider: gtk::DropDown,
    model: gtk::Entry,
    model_hint: gtk::Label,
    /// The saved key was typed for another provider: do not send it to this one unasked.
    foreign_key: Cell<bool>,
    /// The address is being typed: the key must not go to a half-typed host.
    typing_address: Cell<bool>,
    models: gtk::ListBox,
    pick: gtk::MenuButton,
    /// Counts the model list requests, so a late answer to an old one is dropped.
    asked: Cell<u64>,
    /// The endpoint of the last request.
    last: RefCell<Option<Endpoint>>,
    flushes: RefCell<Vec<Flush>>,
    /// Per section: its id, the help line and the result that takes its place after a test.
    results: RefCell<Vec<(&'static str, gtk::Label, gtk::Label)>>,
    summary: gtk::Label,
    /// Show what the settings mean in "Voice in" and in "Voice out".
    pickers: RefCell<Vec<Show>>,
}

/// The whole page, with its bottom bar.
pub fn page(ctx: &Rc<Ctx>) -> gtk::Widget {
    let column = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(14)
        .margin_top(22)
        .margin_bottom(16)
        .margin_start(32)
        .margin_end(32)
        .build();
    let head = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .build();
    head.append(&label(setup::TITLE, "page-title"));
    head.append(&label(setup::HELP, "page-help"));
    column.append(&head);

    let labels: Vec<&str> = Provider::ALL.iter().map(|p| p.label()).collect();
    let models = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .build();
    models.add_css_class("models");
    let page = Rc::new(Page {
        ctx: ctx.clone(),
        provider: gtk::DropDown::from_strings(&labels),
        model: gtk::Entry::builder()
            .placeholder_text("e.g. claude-sonnet-5-6")
            .hexpand(true)
            .build(),
        model_hint: label(setup::NEED_KEY, "field-hint"),
        foreign_key: Cell::new(false),
        typing_address: Cell::new(false),
        models,
        pick: gtk::MenuButton::builder()
            .icon_name("pan-down-symbolic")
            .tooltip_text("Pick a model")
            .sensitive(false)
            .build(),
        asked: Cell::new(0),
        last: RefCell::new(None),
        flushes: RefCell::new(Vec::new()),
        results: RefCell::new(Vec::new()),
        summary: label(BEFORE, "field-hint"),
        pickers: RefCell::new(Vec::new()),
    });
    column.append(&page.model_section());
    let places = Places::from_env();
    page.speech_sections(&column, &places);
    column.append(&page.checker_section());

    let whole = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .build();
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&column)
        .build();
    whole.append(&scroll);
    whole.append(&page.bottom_bar());
    whole.upcast()
}

fn label(text: &str, class: &str) -> gtk::Label {
    let l = gtk::Label::builder().label(text).xalign(0.0).wrap(true).build();
    l.add_css_class(class);
    l
}

/// A field's name on the left, its control on the right, a hint under the control.
fn field(title: &str, control: &impl IsA<gtk::Widget>, hint: Option<&gtk::Label>) -> gtk::Box {
    let row = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(16)
        .build();
    row.add_css_class("field");
    let name = gtk::Label::builder()
        .label(title)
        .xalign(0.0)
        .valign(gtk::Align::Start)
        .margin_top(11)
        .width_request(170)
        .mnemonic_widget(control)
        .build();
    name.add_css_class("field-title");
    row.append(&name);
    let side = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(5)
        .hexpand(true)
        .build();
    side.append(control);
    if let Some(h) = hint {
        side.append(h);
    }
    row.append(&side);
    row
}

fn secret(placeholder: &str) -> gtk::PasswordEntry {
    gtk::PasswordEntry::builder()
        .show_peek_icon(true)
        .placeholder_text(placeholder)
        .hexpand(true)
        .build()
}

/// "Set by $NAME" when the environment decides a setting, else `None`.
fn overridden(cfg: &Config, path: &str) -> Option<String> {
    let env = parachute_config::schema::key(path)?.env?;
    (cfg.effective(path).1 == parachute_config::Source::Env)
        .then(|| format!("Set by ${env} in your environment, which wins over this field"))
}

impl Page {
    /// A titled section. The result of its test takes the place of the help, so nothing moves.
    fn section(&self, id: &'static str, title: &str, help: &str) -> gtk::Box {
        let section = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .build();
        section.add_css_class("setup-section");
        let line = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(12)
            .build();
        let name = label(&title.to_uppercase(), "group-title");
        name.set_wrap(false);
        name.set_valign(gtk::Align::Baseline);
        let help = label(help, "field-hint");
        help.set_hexpand(true);
        help.set_valign(gtk::Align::Baseline);
        line.append(&name);
        line.append(&help);
        let result = label("", "setup-result");
        result.set_visible(false);
        result.set_hexpand(true);
        result.set_valign(gtk::Align::Baseline);
        line.append(&result);
        section.append(&line);
        self.results.borrow_mut().push((id, help, result));
        section
    }

    /// Keep a text field and a setting in step: typing saves after a pause, a change made
    /// elsewhere shows up here. `save` turns what was typed into what is stored, `show` the
    /// other way round, `then` runs after a value was stored.
    fn bind(
        self: &Rc<Self>,
        entry: &impl IsA<gtk::Editable>,
        path: &'static str,
        save: impl Fn(&str) -> String + 'static,
        show: impl Fn(&Config) -> String + 'static,
        then: impl Fn(&Rc<Self>) + 'static,
    ) {
        let entry: gtk::Editable = entry.clone().upcast();
        let store: Rc<dyn Fn()> = {
            let (page, entry) = (Rc::downgrade(self), entry.clone());
            Rc::new(move || {
                let Some(page) = page.upgrade() else { return };
                let value = save(&entry.text());
                let old = page.ctx.cfg.borrow().file_value(path).unwrap_or_default();
                // The same key typed again says it is meant for the new provider.
                let confirmed = path == "secrets.api_key" && page.foreign_key.get() && !value.is_empty();
                if (value != old && page.store(path, &value)) || confirmed {
                    page.clear_results();
                    then(&page);
                }
            })
        };
        let pending: Rc<RefCell<Option<glib::SourceId>>> = Rc::default();
        {
            let (ctx, store, pending) = (self.ctx.clone(), store.clone(), pending.clone());
            entry.connect_changed(move |_| {
                if ctx.loading() {
                    return;
                }
                if let Some(id) = pending.take() {
                    id.remove();
                }
                let (store, done) = (store.clone(), pending.clone());
                pending.replace(Some(glib::timeout_add_local_once(PAUSE, move || {
                    done.take();
                    store();
                })));
            });
        }
        let waiting = pending.clone();
        self.flushes.borrow_mut().push(Box::new(move || {
            if let Some(id) = pending.take() {
                id.remove();
                store();
            }
        }));
        self.ctx.on_reload(move |cfg| {
            // Do not pull the text from under someone typing.
            let value = show(cfg);
            if waiting.borrow().is_none() && entry.text() != value {
                entry.set_text(&value);
            }
            let note = overridden(cfg, path);
            entry.set_sensitive(note.is_none());
            entry.set_tooltip_text(note.as_deref());
        });
    }

    /// Save a setting and say so next to the button.
    fn store(&self, path: &str, value: &str) -> bool {
        let changed = self.ctx.cfg.borrow().file_value(path).as_deref().unwrap_or("") != value.trim();
        let ok = self.ctx.store(path, value);
        if ok && changed {
            self.summary.set_label("Saved.");
        }
        ok
    }

    /// Save the chosen provider. "Other" without an address is saved as `auto`: as `openai` a
    /// run would send that server's key to OpenAI.
    fn store_provider(&self) {
        let provider = self.chosen_provider();
        let nowhere =
            provider == Provider::Other && self.ctx.cfg.borrow().effective("model.base_url").0.is_empty();
        self.store("model.provider", if nowhere { "auto" } else { provider.api() });
    }

    fn chosen_provider(&self) -> Provider {
        Provider::ALL
            .get(self.provider.selected() as usize)
            .copied()
            .unwrap_or(Provider::Anthropic)
    }

    fn model_section(self: &Rc<Self>) -> gtk::Box {
        let section = self.section("model", "Model", setup::MODEL_HELP);
        let address = gtk::Entry::builder().hexpand(true).build();
        let key = secret("Paste your key");
        section.append(&field("Provider", &self.provider, None));
        section.append(&field("Address", &address, None));
        section.append(&field("API key", &key, None));

        let combo = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .build();
        combo.add_css_class("linked");
        combo.append(&self.model);
        combo.append(&self.pick);
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(300)
            .min_content_width(420)
            .propagate_natural_width(true)
            .child(&self.models)
            .build();
        let popover = gtk::Popover::builder().child(&scroll).has_arrow(false).build();
        popover.set_halign(gtk::Align::End);
        self.pick.set_popover(Some(&popover));
        section.append(&field("Model", &combo, Some(&self.model_hint)));
        {
            let page = Rc::downgrade(self);
            self.models.connect_row_activated(move |_, row| {
                let Some(page) = page.upgrade() else { return };
                popover.popdown();
                if let Some(l) = row.child().and_downcast::<gtk::Label>() {
                    page.model.set_text(&l.text());
                }
            });
        }

        // The provider first: the other fields read it.
        {
            let (page, address) = (Rc::downgrade(self), address.clone());
            self.provider.connect_selected_notify(move |_| {
                let Some(page) = page.upgrade() else { return };
                let provider = page.chosen_provider();
                address.set_placeholder_text(Some(provider.address_hint()));
                page.model.set_placeholder_text(Some(provider.model_hint()));
                if page.ctx.loading() {
                    return;
                }
                // Another provider has another address and other models; the key stays for
                // someone who picked the wrong provider first.
                // It is not sent there until they say so.
                let has_key = !page.ctx.cfg.borrow().effective("secrets.api_key").0.is_empty();
                page.foreign_key.set(has_key);
                page.store("model.base_url", "");
                page.store_provider();
                page.store("model.name", "");
                page.clear_results();
                address.set_text(provider.address());
                page.model.set_text("");
                page.ask_models();
            });
        }
        {
            let page = Rc::downgrade(self);
            let address = address.clone();
            self.ctx.on_reload(move |cfg| {
                let Some(page) = page.upgrade() else { return };
                let provider = Endpoint::of(cfg).provider;
                address.set_placeholder_text(Some(provider.address_hint()));
                page.model.set_placeholder_text(Some(provider.model_hint()));
                // "Other" without an address yet is not saved as a provider; keep what was picked.
                let undecided = page.chosen_provider() == Provider::Other
                    && cfg.effective("model.base_url").0.is_empty()
                    && cfg.effective("model.provider").0 != "anthropic";
                if !undecided && let Some(i) = Provider::ALL.iter().position(|p| *p == provider) {
                    page.provider.set_selected(u32::try_from(i).unwrap_or(0));
                }
            });
        }
        {
            let done = {
                let page = Rc::downgrade(self);
                move || {
                    let Some(page) = page.upgrade() else { return };
                    for flush in page.flushes.borrow().iter() {
                        flush();
                    }
                    page.typing_address.set(false);
                    page.ask_models();
                }
            };
            let focus = gtk::EventControllerFocus::new();
            let page = Rc::downgrade(self);
            focus.connect_enter(move |_| {
                if let Some(page) = page.upgrade() {
                    page.typing_address.set(true);
                }
            });
            let left = done.clone();
            focus.connect_leave(move |_| left());
            address.add_controller(focus);
            address.connect_activate(move |_| done());
        }
        let weak = Rc::downgrade(self);
        let provider = move || {
            weak.upgrade()
                .map_or(Provider::Anthropic, |p| p.chosen_provider())
        };
        let provider2 = provider.clone();
        self.bind(
            &address,
            "model.base_url",
            move |typed| provider().saved_address(typed),
            move |cfg| {
                let saved = cfg.effective("model.base_url").0;
                if saved.is_empty() {
                    provider2().address().into()
                } else {
                    saved
                }
            },
            |page| {
                page.store_provider();
                page.ask_models();
            },
        );
        self.bind(
            &key,
            "secrets.api_key",
            |t| t.trim().into(),
            |cfg| cfg.file_value("secrets.api_key").unwrap_or_default(),
            |page| {
                page.foreign_key.set(false);
                // Written out, so `auto` cannot mean something else later.
                page.store_provider();
                page.ask_models();
            },
        );
        self.bind(
            &self.model,
            "model.name",
            |t| t.trim().into(),
            |cfg| cfg.effective("model.name").0,
            |_| {},
        );
        if self.ctx.cfg.borrow().effective("secrets.api_key").0.is_empty() {
            // A new user has one thing to do here: start in that field.
            self.ctx.start.replace(Some(key.clone().upcast()));
        }
        {
            // Once the fields are filled, and whenever the files change.
            let page = Rc::downgrade(self);
            self.ctx.on_reload(move |_| {
                let page = page.clone();
                glib::idle_add_local_once(move || {
                    if let Some(page) = page.upgrade() {
                        page.ask_models();
                    }
                });
            });
        }
        section
    }

    fn hint(&self, text: &str, bad: bool) {
        self.model_hint.set_label(text);
        if bad {
            self.model_hint.add_css_class("bad");
        } else {
            self.model_hint.remove_css_class("bad");
        }
    }

    /// Ask the endpoint for its models and offer them; pick one when none is chosen. Does
    /// nothing when the endpoint is the one asked last.
    fn ask_models(self: &Rc<Self>) {
        let endpoint = Endpoint {
            provider: self.chosen_provider(),
            ..Endpoint::of(&self.ctx.cfg.borrow())
        };
        if self.last.borrow().as_ref() == Some(&endpoint) {
            return;
        }
        if self.typing_address.get() {
            self.offer(&[]);
            self.hint(setup::LEAVE_ADDRESS, false);
            return;
        }
        if self.foreign_key.get() {
            self.offer(&[]);
            self.hint(setup::OTHER_KEY, true);
            return;
        }
        self.last.replace(Some(endpoint.clone()));
        let turn = self.asked.get() + 1;
        self.asked.set(turn);
        self.offer(&[]);
        let missing = match endpoint.provider {
            Provider::Other if endpoint.address.is_empty() => Some(setup::NEED_ADDRESS),
            Provider::Other => None,
            _ if endpoint.key.is_empty() => Some(setup::NEED_KEY),
            _ => None,
        };
        if let Some(text) = missing {
            self.hint(text, false);
            return;
        }
        if !setup::has_scheme(&endpoint.address) {
            self.hint(setup::FIX_SCHEME, true);
            return;
        }
        self.hint("Looking for models …", false);
        let plan = match probe::plan(&self.ctx.cfg.borrow()) {
            Ok(plan) => plan,
            Err(_) => {
                // Nothing saved says whose key this is.
                self.hint(setup::OTHER_KEY, true);
                return;
            }
        };
        let page = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let found = gio::spawn_blocking(move || probe::run(&plan)).await;
            let Some(page) = page.upgrade().filter(|p| p.asked.get() == turn) else {
                return;
            };
            match found {
                Ok(Ok(ids)) if !ids.is_empty() => {
                    let models = setup::chat_models(&ids);
                    page.offer(&models);
                    page.hint(&format!("Found {} models", models.len()), false);
                    let current = page.model.text().trim().to_string();
                    if current.is_empty() {
                        let pick = setup::pick_default("", &models);
                        page.model.set_text(&pick);
                        page.store("model.name", &pick);
                        page.offer(&models);
                    } else if !models.contains(&current) {
                        page.hint(
                            &format!(
                                "Found {} models. {current} is not one of them, check its name",
                                models.len()
                            ),
                            false,
                        );
                    }
                }
                Ok(Ok(_)) => page.hint(
                    "This server does not list its models. Type the model's name",
                    false,
                ),
                Ok(Err(fix)) => page.hint(&fix, true),
                Err(_) => page.hint(setup::FIX_NETWORK, true),
            }
        });
    }

    /// Fill the model menu.
    fn offer(&self, models: &[String]) {
        while let Some(row) = self.models.first_child() {
            self.models.remove(&row);
        }
        for id in models {
            let name = gtk::Label::builder().label(id).xalign(0.0).build();
            if self.model.text() == id.as_str() {
                name.add_css_class("current");
            }
            self.models.append(&name);
        }
        self.pick.set_sensitive(!models.is_empty());
    }

    /// "Voice in" and "Voice out". The fields both may need are shown once, in the first
    /// section that uses them.
    fn speech_sections(self: &Rc<Self>, column: &gtk::Box, places: &Places) {
        let (ins, outs) = {
            let cfg = self.ctx.cfg.borrow();
            (setup::voice_in(places, &cfg), setup::voice_out(places, &cfg))
        };
        let mut pickers = Vec::new();
        for (id, title, help, path, choices) in [
            ("voice_in", "Voice in", setup::VOICE_IN_HELP, "voice.stt", ins),
            ("voice_out", "Voice out", setup::VOICE_OUT_HELP, "voice.tts", outs),
        ] {
            let section = self.section(id, title, help);
            let picker = self.picker(path, Rc::new(choices));
            section.append(&field(
                if id == "voice_in" {
                    "Speech to text"
                } else {
                    "Text to speech"
                },
                &picker.0,
                Some(&picker.2),
            ));
            let eleven = secret("Paste your key");
            let server = gtk::Entry::builder()
                .placeholder_text("e.g. http://localhost:8000/v1")
                .hexpand(true)
                .build();
            self.bind(
                &eleven,
                "secrets.elevenlabs_api_key",
                |t| t.trim().into(),
                |cfg| cfg.file_value("secrets.elevenlabs_api_key").unwrap_or_default(),
                |page| page.sync_pickers(),
            );
            self.bind(
                &server,
                "voice.speech_base_url",
                |t| t.trim().trim_end_matches('/').into(),
                |cfg| cfg.effective("voice.speech_base_url").0,
                |page| page.sync_pickers(),
            );
            let server_key = secret("Paste its key, if it wants one");
            self.bind(
                &server_key,
                "secrets.speech_api_key",
                |t| t.trim().into(),
                |cfg| cfg.file_value("secrets.speech_api_key").unwrap_or_default(),
                |_| {},
            );
            let eleven = field("ElevenLabs key", &eleven, None);
            let address = field("Speech server address", &server, None);
            let server_key = field("Speech server key", &server_key, None);
            let server = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .spacing(8)
                .build();
            server.append(&address);
            server.append(&server_key);
            section.append(&eleven);
            section.append(&server);
            column.append(&section);
            pickers.push((picker.0, picker.1, eleven, server));
        }
        let [a, b] = pickers.as_slice() else { return };
        let update = {
            let (a, b) = (a.clone(), b.clone());
            move || {
                let backend = |p: &gtk::DropDown, c: &Rc<Vec<Choice>>| {
                    c.get(p.selected() as usize).map_or("", |c| c.backend)
                };
                let (hears, speaks) = (backend(&a.0, &a.1), backend(&b.0, &b.1));
                a.2.set_visible(hears == "elevenlabs");
                a.3.set_visible(hears == "local");
                b.2.set_visible(speaks == "elevenlabs" && hears != "elevenlabs");
                b.3.set_visible(speaks == "local" && hears != "local");
            }
        };
        update();
        for p in [&a.0, &b.0] {
            let update = update.clone();
            p.connect_selected_notify(move |_| update());
        }
    }

    /// A drop-down of speech choices that saves the choice, with a note under it.
    fn picker(
        self: &Rc<Self>,
        path: &'static str,
        choices: Rc<Vec<Choice>>,
    ) -> (gtk::DropDown, Rc<Vec<Choice>>, gtk::Label) {
        let labels: Vec<&str> = choices.iter().map(|c| c.label.as_str()).collect();
        let drop = gtk::DropDown::from_strings(&labels);
        let note = label("", "field-hint");
        let show_note = {
            let (note, choices) = (note.clone(), choices.clone());
            move |d: &gtk::DropDown| {
                let text = choices.get(d.selected() as usize).map_or("", setup::note);
                note.set_label(text);
                note.set_visible(!text.is_empty());
            }
        };
        show_note(&drop);
        {
            let (page, choices) = (Rc::downgrade(self), choices.clone());
            drop.connect_selected_notify(move |d| {
                show_note(d);
                let Some(page) = page.upgrade().filter(|p| !p.ctx.loading()) else {
                    return;
                };
                let Some(c) = choices.get(d.selected() as usize) else {
                    return;
                };
                if c.backend == "command" {
                    page.store(&format!("{path}_command"), &c.command);
                }
                page.store(path, c.backend);
                page.clear_results();
            });
        }
        {
            let (drop, choices) = (drop.clone(), choices.clone());
            let show: Show = Rc::new(move |cfg| {
                let at = setup::current(&choices, cfg, path);
                drop.set_selected(u32::try_from(at).unwrap_or(0));
                let note = overridden(cfg, path);
                drop.set_sensitive(note.is_none());
                drop.set_tooltip_text(note.as_deref());
            });
            self.pickers.borrow_mut().push(show.clone());
            self.ctx.on_reload(move |cfg| show(cfg));
        }
        (drop, choices, note)
    }

    /// Show what the settings mean now in "Voice in" and "Voice out": without a choice of its
    /// own, each follows the speech server address and the ElevenLabs key.
    fn sync_pickers(&self) {
        let was = self.ctx.loading.replace(true);
        let cfg = self.ctx.cfg.borrow();
        for show in self.pickers.borrow().iter() {
            show(&cfg);
        }
        drop(cfg);
        self.ctx.loading.set(was);
    }

    fn checker_section(self: &Rc<Self>) -> gtk::Box {
        let section = self.section("checker", "Done-checker", setup::CHECKER_HELP);
        let key = secret("Paste your key (optional)");
        self.bind(
            &key,
            "secrets.typesafe_api_key",
            |t| t.trim().into(),
            |cfg| cfg.file_value("secrets.typesafe_api_key").unwrap_or_default(),
            |page| {
                // A key typed here is meant to be used.
                page.store("checker.jev", "true");
            },
        );
        let privacy = label(
            "With a key, your request and the screen text also go to TypeSafe for the check.",
            "field-hint",
        );
        section.append(&field("TypeSafe Jev key", &key, Some(&privacy)));
        section
    }

    fn clear_results(&self) {
        for (_, help, result) in self.results.borrow().iter() {
            result.set_visible(false);
            help.set_visible(true);
        }
    }

    fn show_result(&self, id: &str, class: &str, text: &str) {
        for (_, help, l) in self.results.borrow().iter().filter(|(i, ..)| *i == id) {
            help.set_visible(false);
            for c in ["ok", "bad", "busy"] {
                l.remove_css_class(c);
            }
            l.add_css_class(class);
            l.set_label(text);
            l.set_visible(true);
        }
    }

    fn bottom_bar(self: &Rc<Self>) -> gtk::Box {
        let bar = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(14)
            .build();
        bar.add_css_class("test-bar");
        let summary = self.summary.clone();
        summary.set_hexpand(true);
        summary.set_valign(gtk::Align::Center);
        let test = gtk::Button::builder()
            .label("Save and test")
            .valign(gtk::Align::Center)
            .build();
        test.add_css_class("primary");
        bar.append(&summary);
        bar.append(&test);
        let page = self.clone();
        test.connect_clicked(move |b| {
            for flush in page.flushes.borrow().iter() {
                flush();
            }
            page.typing_address.set(false);
            // Now it is clear which provider the key is for.
            page.store_provider();
            let no_address = page.chosen_provider() == Provider::Other
                && page.ctx.cfg.borrow().effective("model.base_url").0.is_empty();
            if no_address {
                page.show_result("model", "bad", "✗  Enter the address first.");
                page.summary.set_label("One section needs a fix, marked ✗ above.");
                return;
            }
            if page.model_hint.has_css_class("bad") {
                // Maybe the server is up by now, or the key is meant for this provider.
                page.foreign_key.set(false);
                page.last.take();
                page.ask_models();
            }
            b.set_sensitive(false);
            b.set_label("Testing …");
            for id in ["model", "voice_in", "voice_out", "checker"] {
                page.show_result(id, "busy", "Testing …");
            }
            let mut cmd = parachute();
            cmd.args(["setup", "check", "--json"]);
            let (page, b, summary) = (page.clone(), b.clone(), summary.clone());
            run_async(cmd, move |_, text| {
                b.set_sensitive(true);
                b.set_label("Save and test");
                let found = setup::parse_check(&text);
                if found.is_empty() {
                    page.clear_results();
                    summary.set_label("The test did not run. Is the parachute command installed?");
                    return;
                }
                for (id, ok, line) in &found {
                    let (class, mark) = match ok {
                        Some(true) => ("ok", "✓"),
                        Some(false) => ("bad", "✗"),
                        None => ("busy", "–"),
                    };
                    page.show_result(id, class, &format!("{mark}  {line}"));
                    if id == "model" && page.model_hint.text() == line.as_str() {
                        // Said once is enough.
                        page.model_hint.set_label("");
                    }
                }
                let broken = found.iter().filter(|f| f.1 == Some(false)).count();
                summary.set_label(&match broken {
                    0 => {
                        let keys = page.ctx.cfg.borrow().get("keys.toggle");
                        let caps = parachute_config::keys::pretty(&keys);
                        if super::keys::bindings_file().is_file() {
                            format!("All set. Press {caps} and say what you want.")
                        } else {
                            format!("All set. Next: Key bindings, so {caps} opens Parachute.")
                        }
                    }
                    1 => "One section needs a fix, marked ✗ above.".into(),
                    n => format!("{n} sections need a fix, marked ✗ above."),
                });
            });
        });
        bar
    }
}
