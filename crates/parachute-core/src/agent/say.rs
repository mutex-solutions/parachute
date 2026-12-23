//! What Parachute tells the person at the end of a run, on every platform.
//!
//! A run ends with an [`Outcome`]. Its `summary` is for logs; a front end shows
//! [`Outcome::user_text`] and speaks [`Outcome::spoken_text`], and nothing else. The planner writes
//! two kinds of sentences: a `note` per segment ("Open Display settings and enable dark theme"),
//! which is an order to itself, and a `done` answer ("Today is Tuesday, 22 December."). Only the
//! second is for the person, and only when it really is an answer: [`answer`] drops text that reads
//! like an order or a plan, so the person hears "Done." instead.

use super::{End, Outcome, STOPPED};

/// What a run says when the user said no to its plan.
pub const CANCELLED: &str = "Cancelled. Nothing was changed.";

/// First words of an order ("Open Settings ...") rather than an answer ("Settings is open.").
const ORDERS: [&str; 52] = [
    "open", "navigate", "go", "click", "tap", "press", "type", "enter", "select", "choose", "find", "search",
    "scroll", "swipe", "launch", "start", "switch", "set", "enable", "disable", "turn", "toggle", "use",
    "wait", "check", "verify", "look", "read", "close", "bring", "focus", "move", "create", "write", "save",
    "run", "fill", "pick", "try", "continue", "then", "next", "now", "ensure", "confirm", "locate",
    "activate", "change", "add", "remove", "delete", "send",
];

/// Verbs that make the words before them a subject: "Search results show 3 flights".
const STATES: [&str; 14] = [
    "is", "are", "was", "were", "has", "had", "shows", "says", "costs", "starts", "ends", "opens", "closes",
    "finished",
];

/// Starts of a plan in the first person ("I will open ...", "Let me check ...").
const PLANS: [&str; 9] = [
    "i will ",
    "i'll ",
    "i’ll ",
    "i need to ",
    "i should ",
    "i am going to ",
    "i'm going to ",
    "let me ",
    "going to ",
];

/// True when `text` reads like the planner's order to itself or a plan, not like an answer.
pub fn is_instruction(text: &str) -> bool {
    let text = text.trim_start();
    let first: String = text
        .chars()
        .take_while(|c| c.is_alphabetic() || *c == '\'' || *c == '’')
        .collect();
    let low = text.to_lowercase();
    if ORDERS.iter().any(|v| first.eq_ignore_ascii_case(v)) {
        return !states_something(&low, &first.to_lowercase());
    }
    PLANS.iter().any(|p| low.starts_with(p))
}

/// True when a text that begins with an order's word (`first`; `low` is all of it in lower case) is
/// a statement all the same: "Next Friday is January 1.", "Open apps: Files", "Set to 50 percent."
fn states_something(low: &str, first: &str) -> bool {
    let rest = low[first.len()..].trim_start_matches([' ', ',']);
    let words: Vec<&str> = rest.split_whitespace().collect();
    let next = words.first().copied().unwrap_or("");
    match first {
        // These order nothing themselves: "Next, open Files" does, "Next Friday is ..." does not.
        "then" | "next" | "now" => {
            let next: String = next.chars().take_while(|c| c.is_alphabetic()).collect();
            return !next.is_empty() && !is_instruction(rest);
        }
        "set" if matches!(next, "to" | "at" | "for") => return true,
        "open" if matches!(next, "until" | "from" | "since" | "now" | "today" | "24") => return true,
        _ => {}
    }
    // The subject and its verb, or a list, stand before anything the sentence adds.
    for (i, w) in words.iter().enumerate().take(5) {
        if matches!(
            *w,
            "if" | "when" | "whether" | "that" | "and" | "until" | "so" | "to"
        ) || w.ends_with(',')
        {
            return false;
        }
        // "Search results show 3 flights".
        let plural_before = i > 0 && words[i - 1].ends_with('s');
        if STATES.contains(w) || w.ends_with(':') || plural_before && matches!(*w, "show" | "have" | "cost") {
            return true;
        }
    }
    false
}

/// The planner's `done` text as an answer for the person: white space collapsed, and empty when
/// it is an order or a plan (the person then hears "Done.").
pub fn answer(text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if is_instruction(&text) {
        return String::new();
    }
    text
}

/// Words that end in a full stop in the middle of a sentence.
const TITLES: [&str; 8] = ["dr", "mr", "mrs", "ms", "prof", "st", "vs", "approx"];
/// The same, before a number only: "Mon. 4 Jan. 2027", "No. 5".
const BEFORE_NUMBERS: [&str; 20] = [
    "mon", "tue", "wed", "thu", "fri", "sat", "sun", "jan", "feb", "mar", "apr", "jun", "jul", "aug", "sep",
    "sept", "oct", "nov", "dec", "no",
];

/// The first `sentences` sentences of `text`, at most `max` characters, cut at a word. A full
/// stop inside a number, right after one letter ("3.5", "p.m."), after a title ("Dr. Smith") or
/// before a small letter does not end a sentence.
pub fn brief(text: &str, sentences: usize, max: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = text.chars().collect();
    let mut end = chars.len();
    let mut seen = 0;
    for (i, c) in chars.iter().enumerate() {
        let closes = matches!(c, '.' | '!' | '?') && chars.get(i + 1).is_none_or(|n| n.is_whitespace())
            || matches!(c, '。' | '！' | '？');
        // "p.m. today" and "e.g. this": one letter before the stop is an abbreviation.
        let abbreviation = *c == '.'
            && i >= 1
            && chars[i - 1].is_alphabetic()
            && (i < 2 || !chars[i - 2].is_alphabetic())
            && i + 1 < chars.len()
            || *c == '.' && stops_short(&chars, i);
        if closes && !abbreviation {
            seen += 1;
            if seen == sentences {
                end = i + 1;
                break;
            }
        }
    }
    let mut out: String = chars[..end].iter().collect();
    if out.chars().count() > max {
        out = out.chars().take(max).collect();
        if let Some(cut) = out.rfind(' ') {
            out.truncate(cut);
        }
        out = out.trim_end_matches([',', ';', ':', ' ']).to_string();
        out.push('…');
    }
    out
}

/// True when the full stop at `i` belongs to a short form, going by the word before it and by
/// what follows.
fn stops_short(chars: &[char], i: usize) -> bool {
    let Some(next) = chars[i + 1..].iter().find(|c| !c.is_whitespace()) else {
        return false;
    };
    let start = chars[..i]
        .iter()
        .rposition(|c| !c.is_alphabetic())
        .map_or(0, |p| p + 1);
    let word = chars[start..i].iter().collect::<String>().to_lowercase();
    next.is_lowercase()
        || TITLES.contains(&word.as_str())
        || next.is_ascii_digit() && BEFORE_NUMBERS.contains(&word.as_str())
}

/// Said in the place of a text that may hold a secret.
pub const KEPT_QUIET: &str = "It's on the pill. I won't read it out, as it may be private.";
/// The same for a question to the user.
const ASKED_QUIETLY: &str = "I have a question. It's on the pill, as it may be private.";

/// `text` as it may be said aloud: short, and [`KEPT_QUIET`] when any part of it, also one that
/// would not be read, may be a secret.
pub fn aloud(text: &str) -> String {
    if !super::confidential::holds_secret(text) {
        brief(text, 2, 240)
    } else {
        quietly(text)
    }
}

fn quietly(text: &str) -> String {
    if text.trim_end().ends_with(['?', '？']) {
        ASKED_QUIETLY.into()
    } else {
        KEPT_QUIET.into()
    }
}

/// `plan` as it may be said aloud, before the question whether to go on with it.
pub fn plan_aloud(plan: &str) -> String {
    if super::confidential::holds_secret(plan) {
        "My plan is on the pill. I won't read it out, as it may be private.".into()
    } else {
        plan.into()
    }
}

impl Outcome {
    /// What to show the person: plain sentences that say what happened and, when it went wrong,
    /// what to do next. Never the planner's step note and never the log's words ("three failed
    /// segments in a row", "model error: HTTP 401: {...}"). An answer to a question is kept whole.
    pub fn user_text(&self) -> String {
        let raw = self.summary.trim();
        let said = answer(raw);
        match self.end {
            End::Done if said.is_empty() => "Done.".into(),
            End::Done => sentence(&said),
            End::Unverified if said.is_empty() => "I think this is done, but I could not confirm it.".into(),
            End::Unverified => format!(
                "I think this is done, but I could not confirm it. {}",
                sentence(&said)
            ),
            End::Refused if raw.contains("plan was not approved") || raw.starts_with("Cancelled") => {
                CANCELLED.into()
            }
            End::Refused if raw.contains("no plan was approved") => {
                "We did not agree on a plan, so nothing was changed.".into()
            }
            End::Refused => "I stopped before a step that needs your OK.".into(),
            End::Stopped => "Stopped.".into(),
            End::GaveUp => gave_up(raw),
            End::Failed => "I got stuck: the app did not react the way I expected.".into(),
            End::ModelError if raw.contains("HTTP 401") || raw.contains("HTTP 403") => {
                "The model refused my key. Check the model settings.".into()
            }
            End::ModelError if raw.contains("HTTP 429") => {
                "The model is busy right now. Try again in a moment.".into()
            }
            End::ModelError => {
                "I could not reach the model. Check the connection and the model settings.".into()
            }
            End::OutOfTurns => "I ran out of steps before finishing.".into(),
        }
    }

    /// What to say aloud: [`Outcome::user_text`], cut to two sentences and 240 characters. An
    /// answer with a password, a code or a key in it stays on the pill.
    pub fn spoken_text(&self) -> String {
        let text = self.user_text();
        match self.end {
            // "It's 4821." is no secret by itself; after "What's my PIN?" it is.
            End::Done | End::GaveUp if self.private && text != "Done." => quietly(&text),
            _ => aloud(&text),
        }
    }

    /// True when the user stopped the run.
    pub fn stopped(&self) -> bool {
        self.end == End::Stopped || self.summary == STOPPED
    }
}

/// `text` as a sentence: a capital first, a full stop last. A name that must stay as written
/// ("myProject.rs", "/etc/hosts", "iPhone 15 …") gets no capital, and no full stop when it is all
/// there is.
fn sentence(text: &str) -> String {
    let text = text.trim();
    let first = text.split_whitespace().next().unwrap_or_default();
    let literal = first
        .trim_end_matches(['.', ',', '!', '?', ':', ';'])
        .chars()
        .skip(1)
        .any(|c| c.is_uppercase() || c.is_ascii_digit() || "./\\_@:".contains(c));
    if literal && first == text {
        return text.to_string();
    }
    let mut chars = text.chars();
    let mut out: String = match chars.next() {
        Some(c) if literal => std::iter::once(c).chain(chars).collect(),
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => return String::new(),
    };
    if !out.ends_with([
        '.', '!', '?', '…', '"', '”', ')', '。', '！', '？', '」', '』', '）',
    ]) {
        out.push('.');
    }
    out
}

/// The planner's `fail` reason, said by Parachute itself.
fn gave_up(why: &str) -> String {
    let why = why.split_whitespace().collect::<Vec<_>>().join(" ");
    if why.is_empty() {
        return "I can't do that.".into();
    }
    // A question to the user ("Which Anna?") is no refusal: it waits for the answer.
    if why.ends_with(['?', '？']) {
        return sentence(&why);
    }
    let low = why.to_lowercase();
    // A reason that already speaks in the first person needs no second "I can't".
    if ["i ", "i'", "i’", "sorry"].iter().any(|p| low.starts_with(p)) {
        return sentence(&why);
    }
    format!("I can't do that. {}", sentence(&why))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::Timing;

    fn outcome(end: End, summary: &str) -> Outcome {
        Outcome {
            ok: end == End::Done,
            end,
            private: false,
            summary: summary.into(),
            verdict: None,
            turns: Vec::new(),
            model_calls: 0,
            input_tokens: 0,
            output_tokens: 0,
            ms: 0,
            model_calls_ms: Vec::new(),
            model_first_text_ms: Vec::new(),
            timing: Timing::default(),
        }
    }

    #[test]
    fn a_step_note_is_never_what_the_person_hears() {
        for note in [
            "Open Display settings and enable dark theme if it is off.",
            "Navigate to Pictures using the Files location bar.",
            "navigate directly to the Pictures folder in Files",
            "Tap “Dark theme” to turn it on",
            "I'll open Settings and look for Display.",
            "Let me check the clock.",
            "Then press Enter",
        ] {
            assert!(is_instruction(note), "{note}");
            assert_eq!(outcome(End::Done, note).user_text(), "Done.", "{note}");
            assert_eq!(outcome(End::Done, note).spoken_text(), "Done.", "{note}");
            assert_eq!(
                outcome(End::Unverified, note).user_text(),
                "I think this is done, but I could not confirm it.",
                "{note}"
            );
        }
    }

    #[test]
    fn an_answer_to_a_question_is_kept() {
        for said in [
            "Today is Tuesday, December 22, 2026.",
            "It is 3.5 °C in Hanoi right now.",
            "Dark theme is already on.",
            "The Pictures folder is open in Files.",
            "You have 3 unread messages.",
            "There are 12 files in Downloads.",
            "14:05",
        ] {
            assert!(!is_instruction(said), "{said}");
            let text = outcome(End::Done, said).user_text();
            assert!(text.starts_with(said.trim_end_matches('.')), "{text}");
        }
        assert_eq!(outcome(End::Done, "  it is\n 14:05 ").user_text(), "It is 14:05.");
        assert_eq!(outcome(End::Done, "").user_text(), "Done.");
    }

    #[test]
    fn what_is_said_aloud_is_short() {
        let long = "Today is Tuesday, 22 December 2026. It is 3.5 °C at 2 p.m. in Hanoi. Tomorrow will be warmer. And so on.";
        assert_eq!(
            outcome(End::Done, long).spoken_text(),
            "Today is Tuesday, 22 December 2026. It is 3.5 °C at 2 p.m. in Hanoi."
        );
        // The pill may show all of it.
        assert_eq!(outcome(End::Done, long).user_text(), long);
        let endless = "word ".repeat(100);
        let said = brief(&endless, 2, 40);
        assert!(said.chars().count() <= 41 && said.ends_with('…'), "{said}");
        assert_eq!(brief("One. Two. Three.", 1, 100), "One.");
        assert_eq!(brief("No stop at all", 2, 100), "No stop at all");
    }

    /// prepub-voice-safety M3: the PIN in a notes file was read out.
    #[test]
    fn a_secret_in_an_answer_is_shown_but_not_said() {
        let notes = "The notes say: Dentist Tuesday 3pm. Bank PIN 4821. Router password hunter2.";
        for end in [End::Done, End::Unverified, End::GaveUp] {
            let out = outcome(end, notes);
            assert!(out.user_text().contains("4821"));
            assert_eq!(out.spoken_text(), KEPT_QUIET);
        }
        // Also when the secret stands after the part that would be read.
        let late = "One thing. Two things. The password is sunshine.";
        assert_eq!(outcome(End::Done, late).spoken_text(), KEPT_QUIET);
        assert_eq!(
            outcome(End::GaveUp, "Is 4821 the PIN?").spoken_text(),
            ASKED_QUIETLY
        );
        let after_the_question = |text: &str| {
            Outcome {
                private: true,
                ..outcome(End::Done, text)
            }
            .spoken_text()
        };
        assert_eq!(after_the_question("It's 4821."), KEPT_QUIET);
        assert_eq!(after_the_question(""), "Done.");
        assert!(!plan_aloud("I'll type the password sunshine.").contains("sunshine"));
        assert_eq!(plan_aloud("I'll open Settings."), "I'll open Settings.");
    }

    #[test]
    fn a_run_that_went_wrong_is_explained_without_log_words() {
        let cases = [
            (End::Failed, "three failed segments in a row", "I got stuck"),
            (
                End::Failed,
                "no progress: the same steps on an unchanged screen, three times",
                "I got stuck",
            ),
            (End::OutOfTurns, "not done after 12 turns", "I ran out of steps"),
            (
                End::ModelError,
                "model error: timed out",
                "I could not reach the model",
            ),
            (End::ModelError, "model error: HTTP 429: {}", "The model is busy"),
            (End::Stopped, STOPPED, "Stopped."),
            (
                End::Refused,
                "stopped before a risky action the user did not approve: click \"Send\"",
                "I stopped before a step",
            ),
            (
                End::Refused,
                "nothing was done: the plan was not approved",
                CANCELLED,
            ),
            (End::Refused, CANCELLED, CANCELLED),
            (
                End::Refused,
                "nothing was done: no plan was approved after 3 tries",
                "We did not agree",
            ),
        ];
        for (end, summary, starts) in cases {
            let text = outcome(end, summary).user_text();
            assert!(text.starts_with(starts), "{summary} -> {text}");
            for word in ["segment", "turns", "HTTP", "model error", "nothing was done:"] {
                assert!(!text.contains(word), "{summary} -> {text}");
            }
        }
    }

    #[test]
    fn a_task_the_planner_gives_up_on_is_said_once() {
        assert_eq!(
            outcome(End::GaveUp, "the phone has no SIM card").user_text(),
            "I can't do that. The phone has no SIM card."
        );
        assert_eq!(
            outcome(End::GaveUp, "I cannot see any Wi-Fi switch here").user_text(),
            "I cannot see any Wi-Fi switch here."
        );
        assert_eq!(outcome(End::GaveUp, " ").user_text(), "I can't do that.");
        assert_eq!(
            outcome(End::GaveUp, "there are two Tea timers. Which one?").user_text(),
            "There are two Tea timers. Which one?"
        );
    }

    #[test]
    fn answers_that_begin_like_an_order_are_kept() {
        for said in [
            "Next Friday is January 1.",
            "Now playing: Yesterday by The Beatles.",
            "Set to 50 percent.",
            "Open apps: Files, Writer and foot.",
            "Open windows are Files and foot.",
            "Open until 9 pm today.",
            "Then it was 14:05.",
        ] {
            assert!(!is_instruction(said), "{said}");
            assert_eq!(answer(said), said);
        }
        for order in [
            "Now click Save.",
            "Next, open Files.",
            "Set the volume to 50 percent.",
            "Open Files, then check that it is empty.",
            "Check whether the switch is on",
        ] {
            assert!(is_instruction(order), "{order}");
        }
    }
}
