//! Layout maths: what the pill says in each phase and where every part sits.
//! Pure; text is measured through [`Measure`], so tests need no fonts.
use crate::state::{Control, Model, Phase};

/// Collapsed pill height, logical pixels.
pub const H: f32 = 40.0;
/// The layer surface that holds the pill (it never resizes; the pill animates inside it).
pub const SURFACE_W: f32 = 616.0;
pub const SURFACE_H: f32 = 380.0;
/// Gap between the top of the surface (the bar's lower edge) and the pill.
pub const TOP_GAP: f32 = 18.0;
/// One width for every busy phase (thinking, working, plan check, approval), so Stop never moves.
pub const EXPANDED_W: f32 = 500.0;
/// The idle pill: the mark and Close.
pub const IDLE_W: f32 = 88.0;
const MIN_FIT: f32 = 260.0;
const MAX_FIT: f32 = 560.0;
/// Left edge of the text: 6 padding + 28 mark + 10 gap.
pub const TEXT_X: f32 = 44.0;
pub const TEXT_SIZE: f32 = 13.0;
pub const META_SIZE: f32 = 11.5;
pub const BUTTON_H: f32 = 30.0;
pub const KEY_SIZE: f32 = 10.5;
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
    pub end: End,
    /// Expanded phases: the text under the header, and whether it sits in a well.
    pub body: String,
    pub body_in_well: bool,
    pub primary: String,
    /// The primary button is shown but cannot be pressed.
    pub primary_off: bool,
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
}

/// Results up to this many characters stay on the pill's one line.
const ONE_LINE: usize = 58;
/// How long the idle capsule says that the microphone stays open.
const STILL_LISTENING: f64 = 1.8;

/// The verb of a risky action, for buttons that say what they do ("Send" / "Don't send").
pub fn verb_of(what: &str) -> &'static str {
    let w = what.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|x| w.contains(x));
    if w.starts_with("run ") {
        "Run"
    } else if has(&["delete", "remove", "trash", "erase"]) {
        "Delete"
    } else if has(&["send", "post", "reply", "submit", "publish"]) {
        "Send"
    } else if has(&["buy", "pay", "order", "purchase", "checkout"]) {
        "Pay"
    } else {
        "Allow"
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
const VERBS: [(&str, &str); 60] = [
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
    match VERBS.iter().find(|(v, _)| first.eq_ignore_ascii_case(v)) {
        Some((_, ing)) if rest.is_empty() => (*ing).to_string(),
        Some((_, ing)) => format!("{ing} {rest}"),
        None => step.to_string(),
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

/// A wait's length: whole seconds under a minute ("3 s"), then minutes and seconds.
fn wait_clock(secs: f64) -> String {
    if secs < 60.0 {
        format!("{} s", secs.max(0.0) as u64)
    } else {
        clock(secs)
    }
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

/// Cut to `max` characters by dropping words from the start ("…old-notes.txt with rm").
pub fn keep_end(s: &str, max: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let n = s.chars().count();
    if n <= max {
        return s;
    }
    let tail: String = s.chars().skip(n - max.saturating_sub(1)).collect();
    let tail = match tail.find(' ') {
        Some(i) if i < max / 2 => &tail[i + 1..],
        _ => &tail,
    };
    format!("…{tail}")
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
            end: End::Close,
            body: String::new(),
            body_in_well: false,
            primary: String::new(),
            primary_off: false,
            secondary: String::new(),
            hint: String::new(),
            below: String::new(),
            keycap: String::new(),
            live_dot: false,
            card: false,
        };
        match m.phase {
            Phase::Hidden | Phase::Dismissing | Phase::Opening => c.end = End::None,
            Phase::Listening => c.title = "Listening…".into(),
            Phase::Heard => c.title = shorten(&m.heard, 58),
            Phase::Idle => {
                c.live_dot = m.persistent;
                // Said once, inside the capsule, which then shrinks to the mark.
                if m.persistent && now - m.since < STILL_LISTENING {
                    c.title = "Still listening".into();
                }
            }
            Phase::Working => {
                c.end = End::Stop;
                if m.refused {
                    // The answer was no: say so at once, with no sign of work.
                    c.title = "Not approved, so nothing was done.".into();
                    c.end = End::Close;
                } else if m.stopping {
                    c.title = "Stopping…".into();
                    c.end = End::Close;
                } else {
                    // The headline is what it is doing now; the task comes second.
                    let quiet = now - m.progress_at;
                    c.title = if m.checking {
                        if quiet > 8.0 {
                            "Still checking…"
                        } else {
                            "Checking the result"
                        }
                        .into()
                    } else if !m.status.is_empty() && !(m.status == "Thinking" && quiet > 8.0) {
                        // What it is doing this moment (a model call, a wait, a step) leads.
                        shorten(&format!("{}…", first_upper(&m.status)), 44)
                    } else if m.step_title.is_empty() {
                        if quiet > 8.0 {
                            "Still thinking…"
                        } else {
                            "Thinking…"
                        }
                        .into()
                    } else {
                        shorten(&doing(&first_upper(&m.step_title)), 44)
                    };
                    c.detail = shorten(&first_upper(&m.task), 30);
                    // A one-step task and its step are the same words: say them once.
                    if same_words(&m.step_title, &m.task) {
                        c.detail.clear();
                    }
                    c.meta = if m.step_index > 0 {
                        format!("step {}", m.step_index)
                    } else {
                        String::new()
                    };
                    // Live progress: any wait of over a second counts up, so the pill never
                    // stands still while the model thinks or an app loads.
                    if quiet >= 1.0 {
                        let sep = if c.meta.is_empty() { "" } else { " · " };
                        c.meta = format!("{}{sep}{}", c.meta, wait_clock(quiet));
                    }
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
                    (_, "Delete") => "Delete this?".into(),
                    (_, "Send") => "Send this?".into(),
                    (_, "Pay") => "Pay for this?".into(),
                    _ => "Allow this?".into(),
                };
                c.primary = verb.into();
                c.secondary = format!("Don’t {}", verb.to_lowercase());
                c.keycap = "Esc".into();
                if let Some(a) = &m.ask {
                    // The literal action, whole: a yes to words nobody could read is no yes.
                    c.body = first_upper(a.text.trim());
                    let nothing = match verb {
                        "Run" => "nothing runs",
                        "Delete" => "nothing is deleted",
                        "Send" => "nothing is sent",
                        "Pay" => "nothing is paid",
                        _ => "no",
                    };
                    c.primary_off = m.ask_clipped;
                    c.hint = if m.ask_clipped {
                        "Too long to show in full, so it cannot be allowed here.".into()
                    } else if m.paused {
                        "Paused while the pointer is here.".into()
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
                if let Some(a) = &m.ask {
                    c.body = shorten(&a.text, 210);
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
                let text = first_upper(&m.error);
                if text.chars().count() > ONE_LINE {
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
                if text.is_empty() || (m.result_ok && text == "Done.") {
                    c.title = "Done".into();
                } else if m.result_ok && is_instruction(&text) && !m.task.is_empty() {
                    // The agent's last step is not an answer. Say that it is done, and what was.
                    c.title = "Done".into();
                    // The thing acted on comes last in a request: keep the end.
                    c.detail = keep_end(&first_upper(&m.task), 48);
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

    /// How many lines the body may take.
    pub fn body_lines(&self) -> usize {
        if self.card || self.phase == Phase::Approval {
            6
        } else {
            3
        }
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
    };
    let end_w = if c.end == End::None { 0.0 } else { 8.0 + 28.0 };
    l.title_w = m.width(&c.title, TEXT_SIZE, c.phase == Phase::Working) + 3.0;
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
    let key_block = if c.keycap.is_empty() { 0.0 } else { l.key_w + 4.0 };
    let meta_block = if c.meta.is_empty() { 0.0 } else { 12.0 + l.meta_w };
    l.meta_right = end_w + 6.0 + key_block;
    let right = meta_block + key_block + end_w + 6.0;
    l.w = match c.phase {
        Phase::Hidden | Phase::Opening | Phase::Dismissing => H,
        Phase::Idle if c.title.is_empty() => IDLE_W,
        Phase::Idle => TEXT_X + l.title_w + right.max(14.0),
        Phase::Listening => 228.0,
        Phase::PlanCheck | Phase::Approval | Phase::Heard => EXPANDED_W,
        Phase::Working if c.end == End::Stop => EXPANDED_W,
        _ if c.card => EXPANDED_W,
        _ => (TEXT_X + l.title_w + l.detail_w + right.max(14.0)).clamp(MIN_FIT, MAX_FIT),
    };
    l.text_w = (l.w - TEXT_X - right.max(14.0)).max(0.0);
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
        if c.card {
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
        // A wait of over a second counts up.
        assert_eq!(Content::of(&m, 2.0).meta, "2 s");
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
        assert_eq!(c.title, "Opening the Files application window now");
        assert_eq!(c.meta, "step 3");
        assert_eq!(Content::of(&m, 3.2).meta, "step 3 · 3 s");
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
        assert_eq!(Content::of(&m, 75.0).meta, "step 3 · 1:14");
        let l = layout(&c, &mut Mono);
        assert_eq!(l.w, EXPANDED_W);
        assert!(l.text_w < l.title_w + l.detail_w);
        let right = 12.0 + l.meta_w + l.key_w + 4.0 + 8.0 + 28.0 + 6.0;
        assert!((TEXT_X + l.text_w + right - l.w).abs() < 0.01);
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
            },
        ]);
        assert_eq!(Content::of(&m, 1.0).title, "Empty Trash?");
        // A result that is only the last order is shown as "Done" and the task.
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
        assert!(!c.card);
    }

    #[test]
    fn keep_end_drops_words_from_the_start() {
        assert_eq!(keep_end("delete a.txt", 48), "delete a.txt");
        let cut = keep_end(
            "In the terminal, delete the file ~/parachute-pill-test.txt with rm.",
            48,
        );
        assert_eq!(cut, "…the file ~/parachute-pill-test.txt with rm.");
        assert!(cut.chars().count() <= 48);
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
        // A bare "Done." from the core is the headline "Done", without the task's last order under it.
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
        assert_eq!((c.title.as_str(), c.detail.as_str(), c.card), ("Done", "", false));
    }
}
