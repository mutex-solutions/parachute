//! Layout maths: what the pill says in each phase and where every part sits.
//! Pure; text is measured through [`Measure`], so tests need no fonts.
use crate::state::{Aura, CLICK_GUARD, Control, Model, Phase};

/// Collapsed pill height, logical pixels.
pub const H: f32 = 40.0;
/// The layer surface that holds the pill (it never resizes; the pill animates inside it).
pub const SURFACE_W: f32 = 736.0;
pub const SURFACE_H: f32 = 380.0;
/// Gap between the top of the surface (the bar's lower edge) and the pill.
pub const TOP_GAP: f32 = 18.0;
/// The busy width (heard, thinking, working, plan check, approval) of a short request. A task
/// keeps one width from the words you said to its last step, so Stop never moves.
pub const EXPANDED_W: f32 = 500.0;
/// The busy width of a long request: the pill grows to show it whole, up to this.
pub const MAX_BUSY_W: f32 = 680.0;
/// Room kept in a busy row beside the request: a headline of 22 characters and " · ".
const HEADLINE_ROOM: f32 = 210.0;
/// Room kept at the right of a busy row: the step slot, the Esc key cap and Stop.
const RIGHT_ROOM: f32 = 156.0;
/// The place of the step number or the clock in a busy row. It is kept from the first word to the
/// last, so neither the request nor the number comes and goes with the length of the headline.
const META_SLOT: f32 = 50.0;
/// The idle pill: the mark and Close.
pub const IDLE_W: f32 = 88.0;
const MIN_FIT: f32 = 140.0;
const MAX_FIT: f32 = MAX_BUSY_W;
/// Left edge of the text: 6 padding + 28 mark + 10 gap.
pub const TEXT_X: f32 = 44.0;
pub const TEXT_SIZE: f32 = 13.0;
pub const META_SIZE: f32 = 11.5;
pub const BUTTON_H: f32 = 30.0;
pub const KEY_SIZE: f32 = 10.5;
/// Space between the step number and the key cap.
pub const KEY_GAP: f32 = 12.0;
/// Line height of the hint under the buttons.
pub const HINT_LINE: f32 = 16.0;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
}

/// The glyph at the right end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    None,
    Stop,
    Close,
}

/// What the mark shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    Canopy,
    Check,
    Bang,
    /// Countdown ring instead of the mark.
    Ring,
}

/// The words of one phase.
#[derive(Debug, Clone, PartialEq)]
pub struct Content {
    pub phase: Phase,
    pub glyph: Glyph,
    pub title: String,
    /// Second part of the row, dimmer (the step).
    pub detail: String,
    /// Right-aligned small print (step number, elapsed).
    pub meta: String,
    /// The place of the meta text is kept even while there is none (see [`META_SLOT`]).
    pub meta_slot: bool,
    /// The pill is made wide enough for these words too: the ones that will replace the title.
    pub room_for: &'static str,
    /// The request is left out, not scrolled, when it does not fit beside the headline.
    pub detail_yields: bool,
    pub end: End,
    /// Expanded phases: the text under the header, and whether it sits in a well.
    pub body: String,
    pub body_in_well: bool,
    pub primary: String,
    /// The primary button is shown but cannot be pressed.
    pub primary_off: bool,
    /// The question has only just appeared: its buttons take no click yet and look it.
    pub settling: bool,
    pub secondary: String,
    pub hint: String,
    /// Small note under the pill.
    pub below: String,
    /// A key cap beside the end control ("Esc" while there is work to stop).
    pub keycap: String,
    /// A small dot on the mark: the microphone is live.
    pub live_dot: bool,
    /// A long result or error: the words go under the header as a card without buttons.
    pub card: bool,
    /// The request this task's pill is sized for (see [`busy_width`]).
    pub fit: String,
}

/// A request up to this many characters fits the widest pill's one line.
const HEARD_ONE_LINE: usize = 68;
/// Results up to this many characters stay on the pill's one line.
const ONE_LINE: usize = 58;
/// How long the idle capsule says that the microphone stays open.
const STILL_LISTENING: f64 = 1.8;
/// A wait this long shows its seconds.
const WAIT_SHOWN: f64 = 10.0;
/// An opening pill stays a bare mark this long before it says "Starting…".
const OPENING_QUIET: f64 = 0.7;

/// Words that make an action risky, and the button's verb for them. Whole words only: "Display"
/// is not "Pay" and "Border" is not "Order". The first line that matches wins.
const RISKS: [(&[&str], &str); 13] = [
    (&["delete", "trash", "erase", "format"], "Delete"),
    (&["uninstall"], "Uninstall"),
    (&["remove"], "Remove"),
    (&["discard"], "Discard"),
    (&["send", "reply", "submit"], "Send"),
    (&["post", "publish"], "Post"),
    (&["buy", "pay", "order", "purchase", "checkout", "bid"], "Pay"),
    (&["transfer"], "Transfer"),
    (&["subscribe"], "Subscribe"),
    (&["install"], "Install"),
    (&["call"], "Call"),
    (&["reset"], "Reset"),
    (&["allow", "grant"], "Allow"),
];

/// The verb of a risky action, for buttons that say what they do ("Send" / "Don't send"). A
/// control's own label decides when there is one, not the name of the app around it.
pub fn verb_of(what: &str) -> &'static str {
    if what.get(..4).is_some_and(|w| w.eq_ignore_ascii_case("run ")) {
        return "Run";
    }
    let label = quoted(what).unwrap_or(what).to_lowercase();
    let words: Vec<&str> = label.split(|c: char| !c.is_alphanumeric()).collect();
    if label.contains("sign out") || label.contains("log out") {
        return "Sign out";
    }
    RISKS
        .iter()
        .find(|(risk, _)| risk.iter().any(|r| words.contains(r)))
        .map_or("Allow", |(_, verb)| verb)
}

/// What no answer means, for each verb.
fn no_answer_means(verb: &str) -> &'static str {
    match verb {
        "Run" => "nothing runs",
        "Delete" => "nothing is deleted",
        "Uninstall" => "nothing is uninstalled",
        "Remove" => "nothing is removed",
        "Discard" => "nothing is discarded",
        "Send" => "nothing is sent",
        "Post" => "nothing is posted",
        "Pay" => "nothing is paid",
        "Transfer" => "nothing is transferred",
        "Install" => "nothing is installed",
        "Call" => "no call is made",
        "Reset" => "nothing is reset",
        _ => "no",
    }
}

/// The literal action as a sentence. A command is shown bare, exactly as it will run.
fn action_line(what: &str) -> String {
    let what = what.trim();
    if let Some(cmd) = what
        .strip_prefix("run `")
        .and_then(|c| c.strip_suffix('`'))
        .filter(|c| !c.trim().is_empty())
    {
        return cmd.to_string();
    }
    if let Some(rest) = what.strip_prefix("click ") {
        let line = format!("Parachute will click {}", curly(rest));
        // The button alone does not say who it reaches: say where to look before a yes.
        return match quoted(what).map(str::to_lowercase).as_deref() {
            Some("call" | "send" | "reply" | "post" | "pay" | "transfer") => {
                format!("{line}. Check on the screen who it goes to.")
            }
            _ => line,
        };
    }
    first_upper(&curly(what))
}

/// Straight quotes around a label, as typographic ones.
fn curly(s: &str) -> String {
    match (s.find('"'), s.rfind('"')) {
        (Some(a), Some(b)) if a < b => format!("{}“{}”{}", &s[..a], &s[a + 1..b], &s[b + 1..]),
        _ => s.to_string(),
    }
}

/// The first quoted label in an action ("click "Empty Trash" in Files"), when it is short.
fn quoted(what: &str) -> Option<&str> {
    let open = what.find(['"', '“'])?;
    let rest = &what[open..];
    let first = rest.chars().next()?;
    let rest = &rest[first.len_utf8()..];
    let label = rest[..rest.find(['"', '”'])?].trim();
    let n = label.chars().count();
    (2..=36).contains(&n).then_some(label)
}

/// Verbs a step starts with, and their "-ing" form.
const VERBS: [(&str, &str); 62] = [
    ("calculate", "Calculating"),
    ("compute", "Computing"),
    ("open", "Opening"),
    ("click", "Clicking"),
    ("type", "Typing"),
    ("go", "Going"),
    ("press", "Pressing"),
    ("select", "Selecting"),
    ("find", "Finding"),
    ("search", "Searching"),
    ("read", "Reading"),
    ("check", "Checking"),
    ("verify", "Verifying"),
    ("delete", "Deleting"),
    ("remove", "Removing"),
    ("send", "Sending"),
    ("write", "Writing"),
    ("run", "Running"),
    ("close", "Closing"),
    ("switch", "Switching"),
    ("scroll", "Scrolling"),
    ("wait", "Waiting"),
    ("bring", "Bringing"),
    ("focus", "Focusing"),
    ("save", "Saving"),
    ("copy", "Copying"),
    ("paste", "Pasting"),
    ("move", "Moving"),
    ("create", "Creating"),
    ("set", "Setting"),
    ("use", "Using"),
    ("enter", "Entering"),
    ("launch", "Launching"),
    ("start", "Starting"),
    ("empty", "Emptying"),
    ("list", "Listing"),
    ("sort", "Sorting"),
    ("look", "Looking"),
    ("confirm", "Confirming"),
    ("navigate", "Navigating"),
    ("choose", "Choosing"),
    ("pick", "Picking"),
    ("fill", "Filling"),
    ("add", "Adding"),
    ("show", "Showing"),
    ("get", "Getting"),
    ("make", "Making"),
    ("put", "Putting"),
    ("tap", "Tapping"),
    ("dismiss", "Dismissing"),
    ("download", "Downloading"),
    ("rename", "Renaming"),
    ("change", "Changing"),
    ("update", "Updating"),
    ("toggle", "Toggling"),
    ("activate", "Activating"),
    ("ask", "Asking"),
    ("tell", "Telling"),
    ("reply", "Replying"),
    ("book", "Booking"),
    ("tidy", "Tidying"),
    ("clear", "Clearing"),
];

/// Does `text` read as an order ("Delete the file …") and not as an answer?
fn is_instruction(text: &str) -> bool {
    let first = text.split_whitespace().next().unwrap_or("");
    VERBS.iter().any(|(v, _)| first.eq_ignore_ascii_case(v))
}

/// A step in the form of something going on: "Open Files" reads "Opening Files".
/// Only known verbs change; anything else is shown as it came.
pub fn doing(step: &str) -> String {
    // A headline is not a sentence: no full stop at its end.
    let step = step.trim().trim_end_matches('.');
    let (first, rest) = step.split_once(' ').unwrap_or((step, ""));
    // "Go to Trash" opens it: that reads better than "Going to Trash".
    if first.eq_ignore_ascii_case("go")
        && let Some(place) = rest.strip_prefix("to ").filter(|p| !p.is_empty())
    {
        let place = place.strip_prefix("the ").unwrap_or(place);
        return format!("Opening {place}");
    }
    // "Bring the calculator to the front" is a switch of windows.
    if first.eq_ignore_ascii_case("bring") && !rest.is_empty() {
        let what = [" to ", " forward", " into "]
            .iter()
            .filter_map(|c| rest.find(c))
            .min();
        return format!("Switching to {}", &rest[..what.unwrap_or(rest.len())]);
    }
    match VERBS.iter().find(|(v, _)| first.eq_ignore_ascii_case(v)) {
        Some((_, ing)) if rest.is_empty() => (*ing).to_string(),
        Some((_, ing)) => format!("{ing} {}", first_clause(rest)),
        None if step.chars().count() > HEADLINE_CHARS && !rest.is_empty() => {
            format!("{first} {}", first_clause(rest))
        }
        None => step.to_string(),
    }
}

/// A headline longer than this says one thing only.
const HEADLINE_CHARS: usize = 32;

/// The longest headline there is: it fits the narrowest busy pill beside the step and Stop.
const HEADLINE_MAX: usize = 38;

/// `s` in at most `max` characters, cut between two words.
fn whole_words(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let head: String = s.chars().take(max).collect();
    let end = head.rfind(' ').unwrap_or(head.len());
    format!("{}…", head[..end].trim_end_matches([' ', ',', ';', ':']))
}

/// The action itself: "the Files app and wait for its window" is "the Files app". What comes
/// after "and", "then" or a comma is the next thing, or the check, and has its own moment. Of a
/// clause that is still long, only what it acts on is said: "flights from Hanoi to Da Nang
/// sorted by price" is "flights", so the request keeps its place beside the headline.
fn first_clause(rest: &str) -> &str {
    let long = |s: &str| s.chars().count() + 8 > HEADLINE_CHARS;
    let cut = |s: &'_ str, seps: &[&str], least: usize| {
        seps.iter()
            .filter_map(|sep| s.find(sep))
            .filter(|at| *at >= least)
            .min()
            .unwrap_or(s.len())
    };
    if !long(rest) {
        return rest;
    }
    let clause = &rest[..cut(
        rest,
        &[
            " and ",
            " while ",
            " since ",
            " because ",
            " so ",
            " before ",
            " after ",
            " until ",
            ", then ",
            " then ",
            ", ",
            "; ",
        ],
        4,
    )];
    if clause.chars().count() <= HEADLINE_CHARS {
        return clause;
    }
    let object = &clause[..cut(
        clause,
        &[
            " from ", " to ", " for ", " with ", " that ", " which ", " sorted ", " using ", " on ", " in ",
        ],
        4,
    )];
    // "for flights from …": what is left must still name something.
    if object.split_whitespace().count() >= 2 {
        object
    } else {
        clause
    }
}

/// The same sentence, whatever its capitals and its final full stop.
fn same_words(a: &str, b: &str) -> bool {
    let norm = |s: &str| {
        s.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .trim_end_matches(['.', '!', '…'])
            .to_lowercase()
    };
    !a.is_empty() && norm(a) == norm(b)
}

fn clock(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

fn first_upper(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// Cut to `max` characters at a word end.
pub fn shorten(s: &str, max: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= max {
        return s;
    }
    let cut: String = s.chars().take(max.saturating_sub(1)).collect();
    let cut = match cut.rfind(' ') {
        Some(i) if i > max / 2 => &cut[..i],
        _ => &cut,
    };
    format!("{}…", cut.trim_end_matches([',', '.', ';', ':', ' ']))
}

impl Content {
    /// The words for the model's current phase.
    pub fn of(m: &Model, now: f64) -> Self {
        let mut c = Self {
            phase: m.phase,
            glyph: Glyph::Canopy,
            title: String::new(),
            detail: String::new(),
            meta: String::new(),
            meta_slot: false,
            room_for: "",
            detail_yields: false,
            end: End::Close,
            body: String::new(),
            body_in_well: false,
            primary: String::new(),
            primary_off: false,
            settling: false,
            secondary: String::new(),
            hint: String::new(),
            below: String::new(),
            keycap: String::new(),
            live_dot: false,
            card: false,
            fit: m.fit.clone(),
        };
        match m.phase {
            Phase::Hidden | Phase::Dismissing => c.end = End::None,
            Phase::Opening => {
                // The microphone is usually up at once; when it is not, say what the wait is.
                if now - m.since < OPENING_QUIET {
                    c.end = End::None;
                } else {
                    c.title = "Starting…".into();
                }
            }
            Phase::Listening => c.title = "Listening…".into(),
            Phase::Heard => {
                // What you said is shown whole: on the row, or on two or three lines.
                if m.heard.chars().count() > HEARD_ONE_LINE {
                    c.body = shorten(&m.heard, 400);
                    c.card = true;
                } else {
                    c.title = shorten(&m.heard, 160);
                }
            }
            Phase::Idle => {
                c.live_dot = m.persistent && m.mic_open;
                // Said once, inside the capsule, which then shrinks to the mark.
                if c.live_dot && now - m.since < STILL_LISTENING {
                    c.title = "Still listening".into();
                }
            }
            Phase::Working => {
                c.end = End::Stop;
                if m.refused {
                    // The answer was no: say so at once, with no sign of work.
                    c.title = m.refusal();
                    c.end = End::Close;
                } else if m.stopping {
                    c.title = "Stopping…".into();
                    // The last word takes its place in a moment: the pill moves once, not twice.
                    c.room_for = crate::state::STOPPED;
                    c.end = End::Close;
                } else {
                    // The headline is what it is doing now; the task comes second.
                    let quiet = now - m.progress_at;
                    c.title = if m.checking {
                        if quiet > 8.0 {
                            "Still checking…"
                        } else {
                            "Checking…"
                        }
                        .into()
                    } else if !m.status.is_empty()
                        && !(matches!(m.status.as_str(), "Thinking" | "Planning the next step")
                            && quiet > 8.0)
                    {
                        // What it is doing this moment (a model call, a wait, a step) leads.
                        // Once it has acted the edge glows, and the glow never stands beside
                        // "Thinking": between two steps it is planning.
                        let status = match m.status.as_str() {
                            "Thinking" | "Planning the next step" if m.aura() != Aura::Off => "Planning",
                            "Planning the next step" => "Thinking",
                            // As short as the other two, so the request keeps its place beside it.
                            "Checking the result" => "Checking",
                            other => other,
                        };
                        // Three dots mean that it waits; an action is named without them.
                        let waits = ["Thinking", "Planning", "Checking", "Waiting"]
                            .iter()
                            .any(|w| status.starts_with(w));
                        let status = shorten(&first_upper(status), HEADLINE_MAX);
                        if waits && !status.ends_with('…') {
                            status + "…"
                        } else {
                            status
                        }
                    } else if m.step_title.is_empty() && m.actions > 0 {
                        // It acts before it named a step: the edge glows, so do not say "Thinking".
                        "Working…".into()
                    } else if m.step_title.is_empty() {
                        if quiet > 8.0 {
                            "Still thinking…"
                        } else {
                            "Thinking…"
                        }
                        .into()
                    } else {
                        whole_words(&doing(&first_upper(&m.step_title)), HEADLINE_MAX)
                    };
                    // The request is shown whole: the pill is sized for it, and a longer row scrolls.
                    c.detail = shorten(first_upper(&m.task).trim_end_matches('.'), 160);
                    // A one-step task and its step are the same words: say them once.
                    if same_words(&m.step_title, &m.task) {
                        c.detail.clear();
                    }
                    // Live progress, in a slot of its own: the step, or the clock of a long wait.
                    // One segment of the plan may click six times: each action is a step.
                    let step = m.step_index.max(m.actions);
                    c.meta_slot = true;
                    c.meta = if quiet >= WAIT_SHOWN {
                        clock(quiet)
                    } else if step > 0 {
                        format!("Step {step}")
                    } else {
                        String::new()
                    };
                    // Beside the name of a real action a request that does not fit is left out; it
                    // comes back while the pill thinks, plans or checks.
                    c.detail_yields = !["Thinking", "Planning", "Checking", "Still "]
                        .iter()
                        .any(|g| c.title.starts_with(g));
                    c.keycap = "Esc".into();
                }
            }
            Phase::Approval => {
                c.glyph = Glyph::Ring;
                c.end = End::Stop;
                c.body_in_well = true;
                let verb = m.ask.as_ref().map_or("Allow", |a| verb_of(&a.text));
                // The headline names the thing: the control's own label when there is one.
                let named = m
                    .ask
                    .as_ref()
                    .and_then(|a| quoted(&a.text))
                    .filter(|l| verb != "Run" && !l.eq_ignore_ascii_case(verb));
                c.title = match (named, verb) {
                    (Some(label), _) => format!("{}?", first_upper(label)),
                    (_, "Run") => "Run this command?".into(),
                    (_, "Pay") => "Pay for this?".into(),
                    (_, "Call") => "Make this call?".into(),
                    (_, "Sign out" | "Subscribe") => format!("{verb}?"),
                    _ => format!("{verb} this?"),
                };
                c.primary = verb.into();
                c.secondary = format!("Don’t {}", verb.to_lowercase());
                c.keycap = "Esc".into();
                if let Some(a) = &m.ask {
                    // The literal action, whole: a yes to words nobody could read is no yes.
                    c.body = action_line(&a.text);
                    let nothing = no_answer_means(verb);
                    c.settling = now - a.shown_at < CLICK_GUARD;
                    c.primary_off = m.ask_clipped;
                    c.hint = if m.ask_clipped {
                        "Too long to show in full, so it cannot be allowed here.".into()
                    } else if m.paused {
                        "Paused while the pointer is here.".into()
                    } else if m.mic_open && a.payment {
                        format!("A payment needs a click. You can say no. No answer means {nothing}.")
                    } else if m.mic_open {
                        format!("Say yes or no. No answer means {nothing}.")
                    } else {
                        format!("No answer means {nothing}.")
                    };
                }
            }
            Phase::PlanCheck => {
                // The plan waits a set time: the ring shows how long is left.
                c.glyph = Glyph::Ring;
                c.title = "Here’s the plan".into();
                c.primary = "Start".into();
                c.secondary = "Cancel".into();
                c.keycap = "Esc".into();
                if let Some(a) = &m.ask {
                    c.body = shorten(&a.text, 340);
                    c.hint = if m.paused {
                        "Paused while the pointer is here."
                    } else {
                        "Nothing starts until you say yes or click Start."
                    }
                    .into();
                }
            }
            Phase::Error => {
                c.glyph = Glyph::Bang;
                // The headline says that it did not work: the text says why.
                let text = first_upper(&m.error);
                let text = match text.strip_prefix("I can't do that. ") {
                    Some(why) if !why.trim().is_empty() => first_upper(why.trim()),
                    _ => text,
                }
                .replace('\'', "’");
                if text.ends_with(['?', '？']) {
                    // It needs to know something first: that is not a failure.
                    c.glyph = Glyph::Canopy;
                    c.title = "One question".into();
                    c.body = shorten(&text, 400);
                    c.card = true;
                } else if text.chars().count() > ONE_LINE {
                    c.title = "That did not work".into();
                    c.body = shorten(&text, 400);
                    c.card = true;
                } else {
                    c.title = text;
                }
            }
            Phase::Done => {
                c.glyph = if m.result_ok { Glyph::Check } else { Glyph::Canopy };
                let text = first_upper(&m.result);
                // A headline is not a sentence: a bare "Done." is shown as "Done".
                // The agent's last step ("Delete the file …") is not an answer either.
                let bare = text.is_empty() || (m.result_ok && text == "Done.");
                if let Some(rest) = text.strip_prefix(crate::state::UNSURE).filter(|_| !m.result_ok) {
                    // It may well not be done: what the agent believes stands under an honest headline.
                    let says = match first_upper(rest.trim()) {
                        s if s.is_empty() => "It may be done.".into(),
                        s => shorten(&s, 380),
                    };
                    c.title = "I could not confirm this".into();
                    c.body = format!("{says} Please check.");
                    c.card = true;
                } else if bare || (m.result_ok && is_instruction(&text) && !m.task.is_empty()) {
                    c.title = "Done".into();
                    // With no sentence of its own, the result says what was done: the request.
                    if m.result_ok {
                        c.detail = first_upper(m.task.trim().trim_end_matches('.'));
                        c.detail_yields = true;
                    }
                } else if text.chars().count() > ONE_LINE {
                    // A long answer is read, not skimmed: give it lines.
                    c.title = if m.result_ok { "Done" } else { "Stopped" }.into();
                    c.body = shorten(&text, 400);
                    c.card = true;
                } else {
                    c.title = text;
                }
            }
        }
        c
    }
}

impl Content {
    /// Two rows: a card with a body under the header.
    pub fn expanded(&self) -> bool {
        self.phase.expanded() || self.card
    }

    /// The headline is set in the heavier weight: what it does now, what it asks, and the title
    /// over the text of a card.
    pub fn bold_title(&self) -> bool {
        self.card
            || matches!(
                self.phase,
                Phase::Working | Phase::Approval | Phase::PlanCheck | Phase::Done | Phase::Error
            )
    }

    /// How many lines the body may take.
    pub fn body_lines(&self) -> usize {
        if self.card || self.phase.expanded() { 6 } else { 1 }
    }
}

/// Text measuring, in logical pixels.
pub trait Measure {
    fn width(&mut self, text: &str, size: f32, bold: bool) -> f32;
    /// Height of `text` wrapped to `width`, at most `max_lines` lines.
    fn wrapped_height(&mut self, text: &str, size: f32, width: f32, max_lines: usize) -> f32;
}

/// Where everything sits, relative to the pill's top-left corner. Parts on the
/// right are given as distances from the right edge, because the drawn width
/// is animated and the end control must not move against that edge.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    pub w: f32,
    pub h: f32,
    pub radius: f32,
    /// Width available for title + detail.
    pub text_w: f32,
    pub title_w: f32,
    pub detail_w: f32,
    /// Meta text: distance of its right edge from the pill's right edge, and its width.
    pub meta_right: f32,
    pub meta_w: f32,
    /// End control circle: distance of its left edge from the pill's right edge (28 wide, at y 6).
    pub end_from_right: f32,
    /// Expanded parts (zero-sized when collapsed).
    pub body: Rect,
    pub well: Rect,
    /// Buttons: (distance of the left edge from the pill's right edge, y, width).
    pub primary: (f32, f32, f32),
    pub secondary: (f32, f32, f32),
    pub hint_y: f32,
    /// Key cap: width (0 = none); it sits just left of the end control.
    pub key_w: f32,
    /// The body has more lines than the card shows.
    pub clipped: bool,
    /// How the row's words fit (see [`Row`]).
    pub row: Row,
}

impl Layout {
    /// What the step number takes of the row, with its gap.
    pub fn meta_block(&self, c: &Content) -> f32 {
        let slot = if c.meta_slot { META_SLOT } else { 0.0 };
        match self.meta_w.max(slot) {
            w if w > 0.0 => 12.0 + w,
            _ => 0.0,
        }
    }
}

/// How the title and the detail share the row. Words that do not fit are never cut: the part
/// that is too long scrolls inside its window, slowly, there and back.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Row {
    /// Everything fits.
    Fits,
    /// The headline fits; the detail scrolls in what is left. `over` is what does not fit.
    Detail { over: f32 },
    /// The headline alone is too long: it scrolls and the detail is left out.
    Title { over: f32 },
    /// The headline fits and leaves too little room for the detail, which is left out.
    TitleOnly,
}

impl Row {
    /// Does a part of the row scroll?
    pub fn scrolls(&self) -> bool {
        matches!(self, Self::Detail { .. } | Self::Title { .. })
    }
}

/// The least room in which a scrolling detail is still readable.
const DETAIL_WINDOW: f32 = 200.0;
/// A scrolling row waits this long at each end, and moves at this speed (logical pixels a second).
const MARQUEE_HOLD: f32 = 1.2;
const MARQUEE_SPEED: f32 = 48.0;
/// The way back to the start takes this long, whatever the distance.
const MARQUEE_BACK: f32 = 0.6;

/// How far a row that is `over` too long has scrolled `t` seconds after its words appeared:
/// it waits, runs once to its end, waits, comes back and rests at the start.
pub fn marquee(over: f32, t: f32) -> f32 {
    if over <= 0.5 || t <= MARQUEE_HOLD {
        return 0.0;
    }
    let run = over / MARQUEE_SPEED;
    let at = t - MARQUEE_HOLD;
    if at < run {
        at * MARQUEE_SPEED
    } else if at < run + MARQUEE_HOLD {
        over
    } else {
        let back = ((at - run - MARQUEE_HOLD) / MARQUEE_BACK).clamp(0.0, 1.0);
        over * (1.0 - back * back * (3.0 - 2.0 * back))
    }
}

/// Seconds after which a row that is `over` too long rests again.
pub fn marquee_time(over: f32) -> f32 {
    2.0 * MARQUEE_HOLD + over / MARQUEE_SPEED + MARQUEE_BACK
}

/// The one width of a task's busy phases: wide enough for the request beside a headline,
/// between [`EXPANDED_W`] and [`MAX_BUSY_W`]. It depends on the request alone, so it is the
/// same for the words you said, thinking, every step and a question.
pub fn busy_width(fit: &str, m: &mut dyn Measure) -> f32 {
    let need = TEXT_X + HEADLINE_ROOM + m.width(fit, TEXT_SIZE, false) + RIGHT_ROOM;
    // Whole pixels at every scale step of 0.25 keep the end control on the pixel grid.
    (need / 4.0)
        .ceil()
        .mul_add(4.0, 0.0)
        .clamp(EXPANDED_W, MAX_BUSY_W)
}

/// Compute the target layout of `c`.
pub fn layout(c: &Content, m: &mut dyn Measure) -> Layout {
    let mut l = Layout {
        w: H,
        h: H,
        radius: H / 2.0,
        text_w: 0.0,
        title_w: 0.0,
        detail_w: 0.0,
        meta_right: 0.0,
        meta_w: 0.0,
        end_from_right: 34.0,
        body: Rect::default(),
        well: Rect::default(),
        primary: (0.0, 0.0, 0.0),
        secondary: (0.0, 0.0, 0.0),
        hint_y: 0.0,
        key_w: 0.0,
        clipped: false,
        row: Row::Fits,
    };
    let end_w = if c.end == End::None { 0.0 } else { 8.0 + 28.0 };
    l.title_w = m.width(&c.title, TEXT_SIZE, c.bold_title()) + 3.0;
    l.detail_w = if c.detail.is_empty() {
        0.0
    } else {
        m.width(&format!(" · {}", c.detail), TEXT_SIZE, false)
    };
    l.meta_w = if c.meta.is_empty() {
        0.0
    } else {
        m.width(&c.meta, META_SIZE, false)
    };
    l.key_w = if c.keycap.is_empty() {
        0.0
    } else {
        m.width(&c.keycap, KEY_SIZE, false) + 12.0
    };
    let key_block = if c.keycap.is_empty() {
        0.0
    } else {
        l.key_w + KEY_GAP
    };
    let meta_block = l.meta_block(c);
    l.meta_right = end_w + 6.0 + key_block;
    let right = meta_block + key_block + end_w + 6.0;
    l.w = match c.phase {
        Phase::Hidden | Phase::Dismissing => H,
        Phase::Opening if c.title.is_empty() => H,
        Phase::Idle if c.title.is_empty() => IDLE_W,
        Phase::Idle => TEXT_X + l.title_w + right.max(14.0),
        Phase::Listening => 228.0,
        // The work is over: the pill takes the width of the words it ends with, in one move.
        Phase::Working if c.end == End::Close => {
            let words = l.title_w.max(m.width(c.room_for, TEXT_SIZE, true) + 3.0);
            (TEXT_X + words + right.max(14.0)).clamp(MIN_FIT, MAX_FIT)
        }
        // One width from the words you said to the end of the work.
        Phase::PlanCheck | Phase::Approval | Phase::Heard | Phase::Working => busy_width(&c.fit, m),
        _ if c.card => EXPANDED_W,
        _ => {
            let edges = TEXT_X + right.max(14.0);
            // A request that does not fit beside "Done" is left out, and leaves no gap.
            let detail = if c.detail_yields && edges + l.title_w + l.detail_w > MAX_FIT {
                0.0
            } else {
                l.detail_w
            };
            (edges + l.title_w + detail).clamp(MIN_FIT, MAX_FIT)
        }
    };
    l.text_w = (l.w - TEXT_X - right.max(14.0)).max(0.0);
    l.row = if l.title_w > l.text_w + 1.0 {
        Row::Title {
            over: l.title_w - l.text_w,
        }
    } else if l.detail_w <= 0.0 || l.title_w + l.detail_w <= l.text_w + 1.0 {
        Row::Fits
    } else if !c.detail_yields && l.text_w - l.title_w >= DETAIL_WINDOW {
        Row::Detail {
            over: l.title_w + l.detail_w - l.text_w,
        }
    } else {
        Row::TitleOnly
    };
    if c.expanded() {
        let inner = l.w - 32.0;
        let pad = if c.body_in_well { 10.0 } else { 0.0 };
        let text_h = m.wrapped_height(&c.body, TEXT_SIZE, inner - 2.0 * pad, c.body_lines());
        l.clipped = c.body_in_well
            && m.wrapped_height(&c.body, TEXT_SIZE, inner - 2.0 * pad, c.body_lines() + 1) > text_h + 0.5;
        l.body = Rect::new(16.0 + pad, H + 4.0 + pad, inner - 2.0 * pad, text_h);
        l.well = if c.body_in_well {
            Rect::new(16.0, H + 4.0, inner, text_h + 2.0 * pad)
        } else {
            Rect::default()
        };
        l.radius = 22.0;
        if c.card && c.phase == Phase::Heard {
            // The words you said, beside the mark: no header row.
            let width = l.w - TEXT_X - 50.0;
            let text_h = m.wrapped_height(&c.body, TEXT_SIZE, width, c.body_lines());
            l.body = Rect::new(TEXT_X, 11.0, width, text_h);
            l.h = (text_h + 22.0).max(H);
        } else if c.card {
            l.h = H + 4.0 + text_h + 16.0;
        } else {
            let by = H + 4.0 + text_h + 2.0 * pad + 12.0;
            // Two equal buttons fill the row; the hint sits centred under them.
            let bw = (inner - 8.0) / 2.0;
            l.primary = (16.0 + bw, by, bw);
            l.secondary = (16.0 + bw + 8.0 + bw, by, bw);
            let lines = c.hint.lines().count() as f32;
            l.hint_y = by + BUTTON_H + 10.0;
            l.h = l.hint_y + lines * HINT_LINE + if lines > 0.0 { 10.0 } else { 4.0 };
        }
    }
    l
}

/// The pill as drawn this frame, in surface coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Drawn {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Drawn {
    /// Centred in the surface under the top gap.
    pub fn centred(w: f32, h: f32, dy: f32) -> Self {
        Self {
            x: (SURFACE_W - w) / 2.0,
            y: TOP_GAP + dy,
            w,
            h,
        }
    }
    pub fn rect(&self) -> Rect {
        Rect::new(self.x, self.y, self.w, self.h)
    }
}

/// Rectangles of the controls in surface coordinates (hit areas are a little larger than the drawing).
pub fn controls(c: &Content, l: &Layout, d: &Drawn) -> Vec<(Control, Rect)> {
    let mut out = Vec::new();
    let right = d.x + d.w;
    if c.end != End::None {
        out.push((Control::End, Rect::new(right - 38.0, d.y, 38.0, H)));
    }
    if c.phase.expanded() {
        out.push((
            Control::Primary,
            Rect::new(right - l.primary.0, d.y + l.primary.1, l.primary.2, BUTTON_H),
        ));
        out.push((
            Control::Secondary,
            Rect::new(
                right - l.secondary.0,
                d.y + l.secondary.1,
                l.secondary.2,
                BUTTON_H,
            ),
        ));
    }
    out
}

/// The control under a point of the surface.
pub fn hit(c: &Content, l: &Layout, d: &Drawn, x: f32, y: f32) -> Option<Control> {
    controls(c, l, d)
        .into_iter()
        .find(|(_, r)| r.contains(x, y))
        .map(|(c, _)| c)
}

/// Map a rectangle in global logical pixels to an output: `Some((x, y, w, h))` relative to the
/// output's top-left corner when its centre lies on that output.
pub fn to_output(rect: [i32; 4], out_pos: (i32, i32), out_size: (i32, i32)) -> Option<[i32; 4]> {
    let (cx, cy) = (rect[0] + rect[2] / 2, rect[1] + rect[3] / 2);
    let (lx, ly) = (cx - out_pos.0, cy - out_pos.1);
    if lx < 0 || ly < 0 || lx >= out_size.0 || ly >= out_size.1 {
        return None;
    }
    Some([rect[0] - out_pos.0, rect[1] - out_pos.1, rect[2], rect[3]])
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use parachute_core::ui_event::UiEvent;

    /// 8 pixels per character at size 13, scaled with the size.
    pub struct Mono;
    impl Measure for Mono {
        fn width(&mut self, text: &str, size: f32, _: bool) -> f32 {
            text.chars().count() as f32 * 8.0 * size / 13.0
        }
        fn wrapped_height(&mut self, text: &str, size: f32, width: f32, max_lines: usize) -> f32 {
            let per_line = (width / (8.0 * size / 13.0)).floor().max(1.0);
            let lines = (text.chars().count() as f32 / per_line)
                .ceil()
                .clamp(1.0, max_lines as f32);
            lines * (size * 1.4).round()
        }
    }

    fn model(events: &[UiEvent]) -> Model {
        let mut m = Model::new();
        for (i, e) in events.iter().enumerate() {
            m.apply(e, i as f64 * 0.01);
        }
        m
    }

    #[test]
    fn fixed_widths_of_the_small_states() {
        let m = model(&[UiEvent::Open]);
        let l = layout(&Content::of(&m, 0.0), &mut Mono);
        assert_eq!((l.w, l.h), (40.0, 40.0));
        let m = model(&[UiEvent::Open, UiEvent::Listening]);
        let c = Content::of(&m, 0.0);
        assert_eq!(c.title, "Listening…");
        assert_eq!(layout(&c, &mut Mono).w, 228.0);
        let m = model(&[UiEvent::Open, UiEvent::Idle]);
        // It says once that the microphone stays open, then shrinks to the mark.
        let c = Content::of(&m, 0.5);
        assert_eq!(c.title, "Still listening");
        assert!(layout(&c, &mut Mono).w > 150.0);
        assert_eq!(layout(&Content::of(&m, 3.0), &mut Mono).w, 88.0);
    }

    #[test]
    fn working_fits_its_text_between_the_limits() {
        let m = model(&[UiEvent::Working {
            task: "open files".into(),
        }]);
        let c = Content::of(&m, 0.5);
        // The headline says what it is doing; the task comes second; no clock in the first second.
        assert_eq!(c.title, "Thinking…");
        assert_eq!(c.detail, "Open files");
        assert_eq!(c.meta, "");
        // Only a wait of ten seconds counts up.
        assert_eq!(Content::of(&m, 9.0).meta, "");
        assert_eq!(Content::of(&m, 11.0).meta, "0:11");
        assert_eq!((c.end, c.keycap.as_str()), (End::Stop, "Esc"));
        assert_eq!(Content::of(&m, 9.0).title, "Still thinking…");
        // One width for the whole task, so Stop stays where it is.
        let l = layout(&c, &mut Mono);
        assert_eq!(l.w, EXPANDED_W);
        let m = model(&[
            UiEvent::Working {
                task: "Open the Files app and then go to the Documents folder please".into(),
            },
            UiEvent::Step {
                index: 3,
                title: "open the Files application window now".into(),
            },
        ]);
        let c = Content::of(&m, 0.5);
        assert_eq!(c.title, "Opening the Files application window…");
        assert_eq!(c.meta, "Step 3");
        assert_eq!(Content::of(&m, 3.2).meta, "Step 3");
        // Six clicks of one segment are six steps.
        let mut busy = m.clone();
        busy.actions = 5;
        assert_eq!(Content::of(&busy, 0.5).meta, "Step 5");
        // What the agent is doing this moment leads, until the next step or the check.
        let mut waiting = m.clone();
        waiting.apply(
            &UiEvent::Doing {
                text: "Waiting for Pictures".into(),
            },
            0.0,
        );
        assert_eq!(Content::of(&waiting, 0.5).title, "Waiting for Pictures…");
        // A stalled step shows for how long.
        assert_eq!(Content::of(&m, 75.0).meta, "1:14");
        // A long request: the pill grows to its limit, and what still does not fit scrolls.
        let l = layout(&c, &mut Mono);
        assert_eq!(l.w, MAX_BUSY_W);
        assert!(l.text_w < l.title_w + l.detail_w);
        // Beside the name of an action the request is left out, never cut; the step stays.
        assert!(l.meta_w > 0.0);
        assert_eq!(l.row, Row::TitleOnly);
        // While it checks, the long request is back and scrolls.
        let mut short = m.clone();
        short.checking = true;
        let l2 = layout(&Content::of(&short, 2.0), &mut Mono);
        assert!(
            matches!(l2.row, Row::Detail { over } if over > 0.0),
            "{:?}",
            l2.row
        );
        assert_eq!(l2.w, l.w);
        let right = l.meta_block(&c) + l.key_w + KEY_GAP + 8.0 + 28.0 + 6.0;
        assert!((TEXT_X + l.text_w + right - l.w).abs() < 0.01);
    }

    /// The right edge of the pill is where Stop sits: one width from the words heard to the
    /// last step, whatever the row says.
    #[test]
    fn a_task_keeps_one_width_so_stop_never_moves() {
        let heard = "Open the terminal, run git log";
        let mut m = Model::new();
        let mut widths = Vec::new();
        let mut see = |m: &Model, now: f64| {
            let c = Content::of(m, now);
            let l = layout(&c, &mut Mono);
            widths.push((c.title.clone(), l.w));
            (c, l)
        };
        m.apply(&UiEvent::Heard { text: heard.into() }, 0.0);
        see(&m, 0.1);
        m.apply(&UiEvent::Working { task: heard.into() }, 1.0);
        // Seven words are read back for 1.14 s.
        m.tick(1.2, false);
        let (c, _) = see(&m, 1.3);
        assert_eq!((c.title.as_str(), c.end), ("Thinking…", End::Stop));
        for (i, step) in ["open the terminal", "type git status", "press Enter"]
            .iter()
            .enumerate()
        {
            m.apply(
                &UiEvent::Step {
                    index: i as u32 + 1,
                    title: (*step).into(),
                },
                2.0 + i as f64,
            );
            let (c, l) = see(&m, 2.1 + i as f64);
            // A normal request is shown whole beside every headline: nothing cut, nothing scrolls.
            assert_eq!(c.detail, heard);
            assert_eq!(l.row, Row::Fits, "{}", c.title);
        }
        m.apply(
            &UiEvent::Approval {
                id: 1,
                what: "run `git status`".into(),
                timeout_ms: 9000,
                payment: false,
            },
            6.0,
        );
        see(&m, 6.1);
        m.apply(&UiEvent::StopRequest { from_key: false }, 7.0);
        let (c, _) = see(&m, 7.1);
        assert_eq!((c.title.as_str(), c.end), ("Stopping…", End::Close));
        // Over: it takes at once the width of the words it ends with.
        m.apply(
            &UiEvent::Done {
                ok: false,
                summary: parachute_core::agent::STOPPED.into(),
                text: String::new(),
                ms: 1,
            },
            7.4,
        );
        see(&m, 7.5);
        let [.., (_, stopping), (_, stopped)] = widths.as_slice() else {
            panic!("{widths:?}")
        };
        assert_eq!(stopping, stopped);
        widths.truncate(widths.len() - 2);
        let w = widths[0].1;
        assert!(w > EXPANDED_W && w < MAX_BUSY_W, "{w}");
        assert!(widths.iter().all(|(_, x)| *x == w), "{widths:?}");
        // A short request keeps the classic width.
        assert_eq!(busy_width("Open Files", &mut Mono), EXPANDED_W);
    }

    #[test]
    fn a_normal_request_fits_beside_what_the_planner_does() {
        let task = "Open the calculator and work out 12 times 12.";
        let mut m = model(&[
            UiEvent::Working { task: task.into() },
            UiEvent::Step {
                index: 1,
                title: "Open calculator".into(),
            },
        ]);
        m.apply(
            &UiEvent::Doing {
                text: "Planning the next step".into(),
            },
            0.0,
        );
        for t in [0.5, 2.5, 5.0] {
            let c = Content::of(&m, t);
            // The edge glows once it acts, and the glow never stands beside "Thinking".
            assert_eq!((c.title.as_str(), m.aura()), ("Planning…", Aura::Work));
            assert_eq!(layout(&c, &mut Mono).row, Row::Fits, "at {t} s");
        }
    }

    #[test]
    fn a_long_step_is_one_short_headline() {
        assert_eq!(
            doing("Bring the calculator to the front"),
            "Switching to the calculator"
        );
        assert_eq!(
            doing("Calculate 12 multiplied by 12"),
            "Calculating 12 multiplied by 12"
        );
        assert_eq!(
            doing("Verifying the arithmetic independently while leaving the calculator open"),
            "Verifying the arithmetic independently"
        );
    }

    #[test]
    fn an_error_card_says_once_that_it_did_not_work() {
        let why = "The calculator does not show its display to other apps, so I can't check it.";
        let m = model(&[UiEvent::Error {
            message: format!("I can't do that. {why}"),
        }]);
        let c = Content::of(&m, 0.5);
        assert_eq!(c.title, "That did not work");
        assert_eq!(c.body, why.replace('\'', "’"));
        let asks = model(&[UiEvent::Error {
            message: "Which Anna?".into(),
        }]);
        let c = Content::of(&asks, 0.5);
        assert_eq!(
            (c.title.as_str(), c.body.as_str()),
            ("One question", "Which Anna?")
        );
    }

    #[test]
    fn a_row_that_is_too_long_scrolls_there_and_back() {
        assert_eq!(marquee(0.0, 5.0), 0.0);
        let over = 96.0;
        let run = over / MARQUEE_SPEED;
        assert_eq!(marquee(over, 0.5), 0.0);
        assert!((marquee(over, MARQUEE_HOLD + run / 2.0) - over / 2.0).abs() < 0.01);
        assert_eq!(marquee(over, MARQUEE_HOLD + run + 0.5), over);
        // One pass, then it rests at the start for good.
        assert_eq!(marquee(over, marquee_time(over) + 0.01), 0.0);
        assert_eq!(marquee(over, 60.0), 0.0);
        // A headline that alone is too long is cut between two words, so it never has to scroll.
        let m = model(&[
            UiEvent::Working { task: "t".into() },
            UiEvent::Step {
                index: 1,
                title: "type the whole of the first paragraph of the letter to the landlord again".into(),
            },
        ]);
        let c = Content::of(&m, 1.0);
        assert!(
            c.title.ends_with('…') && c.title.chars().count() <= HEADLINE_MAX + 1,
            "{}",
            c.title
        );
        assert!(
            "Typing the whole of the first paragraph of the letter"
                .starts_with(c.title.trim_end_matches('…'))
        );
        assert_eq!(layout(&c, &mut Mono).row, Row::Fits);
    }

    #[test]
    fn an_action_before_any_step_is_work_not_thinking() {
        let mut m = model(&[UiEvent::Working { task: "t".into() }]);
        assert_eq!(Content::of(&m, 0.1).title, "Thinking…");
        assert_eq!(m.aura(), crate::state::Aura::Off);
        m.apply(
            &UiEvent::Action {
                label: "click".into(),
                kind: parachute_core::ui_event::ActionKind::Click,
                rect: None,
            },
            0.2,
        );
        assert_eq!(Content::of(&m, 0.3).title, "Working…");
        assert_eq!(m.aura(), crate::state::Aura::Work);
    }

    #[test]
    fn a_result_nobody_could_check_is_not_called_a_failure() {
        let done = |text: &str| {
            let m = model(&[UiEvent::Done {
                ok: false,
                summary: String::new(),
                text: text.into(),
                ms: 1,
            }]);
            (m.phase, Content::of(&m, 1.0))
        };
        let (phase, c) = done("I think this is done, but I could not confirm it. 12 times 12 is 144.");
        assert_eq!(phase, Phase::Done);
        assert_eq!(c.title, "I could not confirm this");
        assert_eq!(
            (c.body.as_str(), c.card),
            ("12 times 12 is 144. Please check.", true)
        );
        let (_, c) = done(crate::state::UNSURE);
        assert_eq!(c.body, "It may be done. Please check.");
    }

    #[test]
    fn a_long_result_gets_a_card_and_a_short_one_stays_on_the_pill() {
        let done = |summary: &str| {
            model(&[UiEvent::Done {
                ok: true,
                summary: summary.into(),
                text: String::new(),
                ms: 1,
            }])
        };
        let c = Content::of(&done("Documents is open."), 1.0);
        assert!(!c.card && c.title == "Documents is open.");
        assert_eq!(layout(&c, &mut Mono).h, H);
        let long = "Opened LibreOffice Writer, typed the sentence and checked that the document holds exactly one match.";
        let c = Content::of(&done(long), 1.0);
        assert!(c.card && c.title == "Done" && c.body == long);
        let l = layout(&c, &mut Mono);
        assert_eq!(l.w, EXPANDED_W);
        assert!(l.h > H + 30.0 && l.h < 160.0, "{}", l.h);
        // A card has no buttons to hit.
        let d = Drawn::centred(l.w, l.h, 0.0);
        assert!(controls(&c, &l, &d).iter().all(|(k, _)| *k == Control::End));
    }

    #[test]
    fn buttons_say_what_they_do() {
        assert_eq!(verb_of("run `rm -rf ~/old`"), "Run");
        assert_eq!(verb_of("press Enter in Slack (may send a message)"), "Send");
        assert_eq!(verb_of("permanent delete"), "Delete");
        // Whole words of the control's own label, not letters inside another word or the app's name.
        assert_eq!(verb_of("click \"Allow display access\""), "Allow");
        assert_eq!(verb_of("click \"Call\" in Order Desk"), "Call");
        assert_eq!(verb_of("click \"Sign out\""), "Sign out");
        assert_eq!(action_line("run `rm -r ~/old`"), "rm -r ~/old");
        assert_eq!(
            action_line("click \"Empty Trash\" in Files"),
            "Parachute will click “Empty Trash” in Files"
        );
        assert_eq!(verb_of("click \"Buy now\""), "Pay");
        assert_eq!(verb_of("click \"Next\""), "Allow");
    }

    #[test]
    fn approval_expands_and_two_equal_buttons_fill_the_row() {
        let m = model(&[
            UiEvent::Working { task: "t".into() },
            UiEvent::Approval {
                id: 1,
                what: "click \"Empty Trash\" in Files".into(),
                timeout_ms: 20_000,
                payment: false,
            },
        ]);
        let c = Content::of(&m, 1.0);
        assert_eq!(c.glyph, Glyph::Ring);
        assert_eq!(
            (c.primary.as_str(), c.secondary.as_str()),
            ("Delete", "Don’t delete")
        );
        assert_eq!(c.hint, "No answer means nothing is deleted.");
        assert_eq!(c.keycap, "Esc");
        let l = layout(&c, &mut Mono);
        assert_eq!(l.w, EXPANDED_W);
        assert!(l.h > 130.0 && l.h < 200.0, "{}", l.h);
        assert_eq!(l.radius, 22.0);
        let d = Drawn::centred(l.w, l.h, 0.0);
        let cs = controls(&c, &l, &d);
        let primary = cs
            .iter()
            .find(|(k, _)| *k == Control::Primary)
            .map(|(_, r)| *r)
            .unwrap_or_default();
        let secondary = cs
            .iter()
            .find(|(k, _)| *k == Control::Secondary)
            .map(|(_, r)| *r)
            .unwrap_or_default();
        assert!((primary.right() - (d.x + d.w - 16.0)).abs() < 0.01);
        assert!((secondary.right() - (primary.x - 8.0)).abs() < 0.01);
        assert!((secondary.x - (d.x + 16.0)).abs() < 0.01);
        assert!((primary.w - secondary.w).abs() < 0.01);
        assert!(primary.bottom() < d.y + l.hint_y);
        assert!(l.well.bottom() < l.primary.1);
        // Everything stays inside the surface.
        assert!(d.h + TOP_GAP + 28.0 <= SURFACE_H);
    }

    #[test]
    fn hit_testing_finds_the_controls_only() {
        let m = model(&[UiEvent::Working { task: "t".into() }]);
        let c = Content::of(&m, 1.0);
        let l = layout(&c, &mut Mono);
        let d = Drawn::centred(l.w, l.h, 0.0);
        assert_eq!(hit(&c, &l, &d, d.x + d.w - 20.0, d.y + 20.0), Some(Control::End));
        assert_eq!(hit(&c, &l, &d, d.x + 60.0, d.y + 20.0), None);
        assert_eq!(hit(&c, &l, &d, d.x + d.w + 5.0, d.y + 20.0), None);
    }

    #[test]
    fn the_stop_control_keeps_its_place_at_the_right_edge() {
        // Working -> approval: the pill is centred, so the right edge moves, but the control's
        // offset from that edge is the same in every phase.
        let w = model(&[UiEvent::Working { task: "t".into() }]);
        let a = model(&[
            UiEvent::Working { task: "t".into() },
            UiEvent::Approval {
                id: 1,
                what: "x".into(),
                timeout_ms: 1000,
                payment: false,
            },
        ]);
        let lw = layout(&Content::of(&w, 0.0), &mut Mono);
        let la = layout(&Content::of(&a, 0.0), &mut Mono);
        assert_eq!(lw.end_from_right, la.end_from_right);
    }

    #[test]
    fn steps_read_as_something_going_on_and_approvals_name_the_thing() {
        assert_eq!(doing("Open Files"), "Opening Files");
        assert_eq!(doing("click \"Empty Trash\""), "Clicking \"Empty Trash\"");
        assert_eq!(doing("Sorting by price"), "Sorting by price");
        assert_eq!(doing("Reticulate splines"), "Reticulate splines");
        assert_eq!(
            doing("search for flights from Hanoi to Da Nang on Friday sorted by price"),
            "Searching for flights"
        );
        assert_eq!(doing("Go to Trash"), "Opening Trash");
        assert_eq!(doing("Go to the Documents folder."), "Opening Documents folder");
        assert_eq!(doing("Open GNOME Papers."), "Opening GNOME Papers");
        assert!(same_words("Open GNOME Papers.", "open gnome  papers"));
        assert!(!same_words("", ""));
        let m = model(&[
            UiEvent::Working {
                task: "Open GNOME Papers".into(),
            },
            UiEvent::Step {
                index: 1,
                title: "Open GNOME Papers.".into(),
            },
        ]);
        let c = Content::of(&m, 1.0);
        assert_eq!(
            (c.title.as_str(), c.detail.as_str()),
            ("Opening GNOME Papers", "")
        );
        assert_eq!(quoted("click “Empty Trash” in Files"), Some("Empty Trash"));
        assert_eq!(quoted("run `rm x`"), None);
        let m = model(&[
            UiEvent::Working { task: "t".into() },
            UiEvent::Approval {
                id: 1,
                what: "click \"Empty Trash\" in Files".into(),
                timeout_ms: 20_000,
                payment: false,
            },
        ]);
        assert_eq!(Content::of(&m, 1.0).title, "Empty Trash?");
        // A result that is only the last order is shown as "Done" and the request.
        let m = model(&[
            UiEvent::Working {
                task: "delete the file a.txt".into(),
            },
            UiEvent::Done {
                ok: true,
                summary: "Delete the specified file with rm.".into(),
                text: String::new(),
                ms: 1,
            },
        ]);
        let c = Content::of(&m, 1.0);
        assert_eq!(
            (c.title.as_str(), c.detail.as_str()),
            ("Done", "Delete the file a.txt")
        );
        assert!(!c.card && layout(&c, &mut Mono).row == Row::Fits);
    }

    /// A payment takes no spoken yes, so the pill must not ask for one.
    #[test]
    fn the_hint_of_a_payment_asks_for_a_click() {
        let hint = |payment: bool| {
            let mut m = model(&[
                UiEvent::Working { task: "t".into() },
                UiEvent::Approval {
                    id: 1,
                    what: "click \"Pay $49.00\"".into(),
                    timeout_ms: 20_000,
                    payment,
                },
            ]);
            m.mic_open = true;
            Content::of(&m, 1.0).hint
        };
        assert!(hint(false).starts_with("Say yes or no."), "{}", hint(false));
        assert!(
            hint(true).starts_with("A payment needs a click."),
            "{}",
            hint(true)
        );
    }

    #[test]
    fn shorten_cuts_at_words() {
        assert_eq!(shorten("short", 10), "short");
        assert_eq!(shorten("open the files app now", 14), "open the…");
        assert_eq!(shorten("a  b\n c", 10), "a b c");
        assert!(shorten("supercalifragilistic", 8).chars().count() <= 8);
    }

    #[test]
    fn rect_maps_to_the_output_that_holds_its_centre() {
        // The mini PC: DP-5 at (400, 1350), 1600x1000 logical.
        assert_eq!(
            to_output([500, 1400, 100, 40], (400, 1350), (1600, 1000)),
            Some([100, 50, 100, 40])
        );
        assert_eq!(to_output([0, 0, 100, 40], (400, 1350), (1600, 1000)), None);
        assert_eq!(to_output([1990, 1400, 100, 40], (400, 1350), (1600, 1000)), None);
    }

    #[test]
    fn done_and_error_words() {
        let m = model(&[
            UiEvent::Working { task: "t".into() },
            UiEvent::Done {
                ok: true,
                summary: "documents is open.".into(),
                text: String::new(),
                ms: 1,
            },
        ]);
        let c = Content::of(&m, 1.0);
        assert_eq!(
            (c.glyph, c.title.as_str(), c.end),
            (Glyph::Check, "Documents is open.", End::Close)
        );
        let m = model(&[UiEvent::Error {
            message: "no microphone found".into(),
        }]);
        let c = Content::of(&m, 1.0);
        assert_eq!((c.glyph, c.title.as_str()), (Glyph::Bang, "No microphone found"));
        // A bare "Done." from the core is the headline "Done", with the request beside it.
        let m = model(&[
            UiEvent::Working { task: "t".into() },
            UiEvent::Done {
                ok: true,
                summary: String::new(),
                text: "Done.".into(),
                ms: 1,
            },
        ]);
        let c = Content::of(&m, 1.0);
        assert_eq!(
            (c.title.as_str(), c.detail.as_str(), c.card),
            ("Done", "T", false)
        );
    }
}
