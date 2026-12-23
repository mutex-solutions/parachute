//! Questions Parachute asks aloud, and what counts as a yes.
//!
//! The screen shows a risky step whole (`click "Delete"`, ``run `rm -rf x` ``). Aloud it is a
//! short human question: [`question`] makes "Delete Tea?" or "Delete old and everything in it for
//! good?" of it, naming the action and its target. It never reads out a command, typed text, or
//! anything that could be a secret; what it leaves out, it says it left out.
//!
//! [`consent`] reads the answer. A risky step needs a clear yes, and everything else is a no or
//! unclear (asked once more by the front end, then refused). A payment
//! ([`About::payment`](super::policy::About::payment)) takes no spoken yes at all: [`NEEDS_A_TAP`].
//!
//! The microphone may hear the question from the loudspeaker. So **no piece of a question is a
//! yes** ("Confirm it?" is never asked): an echo, however it is cut, cannot approve anything. The
//! tests hold every question to that.

pub use super::aloud::{holds_a_yes, question};
use super::consent::only_acknowledges;
pub use super::consent::{Consent, consent};
use super::plan::{self, PlanDecision, word_list};
use super::{End, Outcome};

/// Said before the question is asked a second time. It holds no word that is a yes.
pub const NOT_CLEAR: &str = "Sorry, I didn't catch that.";

/// Said when a payment gets a spoken yes: only a tap allows one, also when everything else is
/// hands-free. It holds no word that is a yes.
pub const NEEDS_A_TAP: &str = "A payment needs a tap on the pill. You can still say no.";

/// What Parachute offers when a run did not end well, so the next word can be spoken too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Offer {
    /// It did not work, and trying again may help.
    TryAgain,
    /// It may be done; nobody could check. The user can see it.
    DidItWork,
    /// The planner needs something only the user knows; its words already ask for it.
    Tell,
    /// It cannot be done, and the user was told why. Nothing is asked; "try again" still works.
    Retry,
}

impl Offer {
    /// The name in the JSON of the phone's core.
    pub fn name(self) -> &'static str {
        match self {
            Self::TryAgain => "try_again",
            Self::DidItWork => "did_it_work",
            Self::Tell => "tell",
            Self::Retry => "retry",
        }
    }

    /// Whether the user was asked something. If not, a stop does not answer the offer: it closes
    /// the session.
    pub fn asks(self) -> bool {
        self != Self::Retry
    }

    /// What is said after the outcome. Empty when the outcome's own words are the question, or when
    /// nothing is asked.
    pub fn question(self) -> &'static str {
        match self {
            Self::TryAgain => TRY_AGAIN,
            Self::DidItWork => "Did that work?",
            Self::Tell | Self::Retry => "",
        }
    }
}

/// The offer after a failure.
pub const TRY_AGAIN: &str = "Want me to try again?";

/// "Try again", "retry": a yes to [`TRY_AGAIN`] in the user's own words.
pub fn asks_again(reply: &str) -> bool {
    let words = word_list(reply);
    // "No, try again."
    let from = usize::from(words.first().is_some_and(|w| w == "no"));
    let words: Vec<String> = words
        .into_iter()
        .skip(from)
        .filter(|w| {
            ![
                "please",
                "yes",
                "yeah",
                "ok",
                "okay",
                "just",
                "parachute",
                "it",
                "that",
                "can",
                "could",
                "you",
                "let's",
                "hey",
                "thanks",
                "thank",
                "now",
                "so",
                "well",
            ]
            .contains(&w.as_str())
        })
        .collect();
    [
        "try again",
        "retry",
        "again",
        "do again",
        "one more time",
        "once more",
        "do one more time",
        "do once more",
        "try once more",
        "try one more time",
    ]
    .contains(&words.join(" ").as_str())
}

/// What the user's next words mean while an [`Offer`] stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    /// Run the same task again.
    Again,
    /// It worked.
    Fine,
    /// No, thanks; to [`Offer::DidItWork`] it means "it did not".
    No,
    /// The missing piece the planner asked for: see [`told`].
    Told,
    /// A stop: the offer is off, and nothing is asked again. The front ends find it, with the stop
    /// words of the voice crate, before they call [`after_offer`].
    Stopped,
    /// A hesitation ("um", "wait"): the offer stands, and the answer is still to come.
    Later,
    /// Nothing about the offer: a request of its own.
    Request,
}

impl Next {
    /// The name in the JSON of the phone's core.
    pub fn name(self) -> &'static str {
        match self {
            Self::Again => "again",
            Self::Fine => "fine",
            Self::No => "no",
            Self::Told => "told",
            Self::Stopped => "stopped",
            Self::Later => "later",
            Self::Request => "request",
        }
    }
}

/// These say yes to a question, and with no question they can be a request of their own.
const CAN_BE_A_REQUEST: &[&str] = &["continue", "go on", "proceed", "do it", "go ahead"];
/// The words that may stand next to a hesitation in a bare answer ("oh, okay").
const BARE_ANSWER: &[&str] = &[
    "yes",
    "yeah",
    "yep",
    "yup",
    "ok",
    "okay",
    "sure",
    "right",
    "alright",
    "all",
    "fine",
    "oui",
    "ja",
    "no",
    "nope",
    "nah",
    "non",
    "nein",
    "không",
    "please",
    "thanks",
    "thank",
    "you",
    "parachute",
];
/// The words of a hesitation.
const HESITATES: &[&str] = &[
    "hmm", "hm", "um", "uh", "er", "wait", "well", "so", "and", "but", "oh",
];

/// Whether `reply` is a bare yes or no, or a hesitation ("okay", "no thanks", "hmm"). When nothing
/// is asked this is a late answer, or was not meant for Parachute: it is no request.
pub fn only_an_answer(reply: &str) -> bool {
    let words = word_list(reply);
    let among = |list: &[&str]| words.iter().any(|w| list.contains(&w.as_str()));
    let nothing_else = words
        .iter()
        .all(|w| BARE_ANSWER.contains(&w.as_str()) || HESITATES.contains(&w.as_str()));
    if words.is_empty() || CAN_BE_A_REQUEST.contains(&words.join(" ").as_str()) {
        return false;
    }
    nothing_else && among(HESITATES) || !matches!(plan::interpret(reply), PlanDecision::Change(_))
}

/// Whether `reply` is nothing but a hesitation.
fn hesitates(reply: &str) -> bool {
    let words = word_list(reply);
    !words.is_empty() && words.iter().all(|w| HESITATES.contains(&w.as_str()))
}

/// Reads `reply` while `offer` stands. A no with more to it ("no, open the other one") is a
/// request, so nothing the user asks for is lost.
pub fn after_offer(offer: Offer, reply: &str) -> Next {
    let plain_no = plan::interpret(reply) == PlanDecision::Reject && consent(reply, "") == Consent::No;
    let yes = consent(reply, offer.question()) == Consent::Yes;
    match offer {
        Offer::Retry if asks_again(reply) => Next::Again,
        // Nothing was asked, so a bare yes or no answers nothing. "Try again" may still come.
        Offer::Retry if only_an_answer(reply) => Next::Later,
        Offer::Retry => Next::Request,
        _ if hesitates(reply) => Next::Later,
        _ if plain_no => Next::No,
        Offer::Tell => Next::Told,
        // "Fine, thank you" is no yes to another run, and no request either.
        Offer::TryAgain if only_acknowledges(reply) => Next::No,
        Offer::DidItWork if only_acknowledges(reply) => Next::Fine,
        Offer::TryAgain if yes || asks_again(reply) => Next::Again,
        Offer::DidItWork if asks_again(reply) => Next::Again,
        Offer::DidItWork if yes || worked(reply) == Some(true) => Next::Fine,
        Offer::DidItWork if worked(reply) == Some(false) => Next::No,
        Offer::TryAgain | Offer::DidItWork => Next::Request,
    }
}

/// "It worked", "it didn't work".
fn worked(reply: &str) -> Option<bool> {
    let words = word_list(reply).join(" ");
    let words = words
        .strip_prefix("yes ")
        .or(words.strip_prefix("no "))
        .unwrap_or(&words);
    match words {
        "it worked" | "it did" | "that worked" | "it works" => Some(true),
        "it didn't" | "it did not" | "it didn't work" | "that didn't work" | "it did not work" => Some(false),
        _ => None,
    }
}

/// `task` with what the user told the planner when it asked.
pub fn told(task: &str, asked: &str, reply: &str) -> String {
    let asked = asked.split_whitespace().collect::<Vec<_>>().join(" ");
    format!("{task}\n\nYOU ASKED THE USER: {asked}\nTHE USER ANSWERED: {reply}")
}

impl Outcome {
    /// What to offer after this end, if anything. Never after a no or a stop.
    pub fn offer(&self) -> Option<Offer> {
        match self.end {
            End::Failed | End::OutOfTurns => Some(Offer::TryAgain),
            // A refused key does not get better by asking again.
            End::ModelError if self.summary.contains("HTTP 401") || self.summary.contains("HTTP 403") => None,
            End::ModelError => Some(Offer::TryAgain),
            End::Unverified => Some(Offer::DidItWork),
            End::GaveUp if self.summary.trim_end().ends_with(['?', '？']) => Some(Offer::Tell),
            End::GaveUp => Some(Offer::Retry),
            End::Done | End::Refused | End::Stopped => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::policy::About;
    use super::*;

    /// Every shape of a risky step (policy.rs), and names from the screen that try something.
    const STEPS: &[(&str, &str)] = &[
        (r#"click "Delete""#, ""),
        (r#"click "Delete""#, "1m Timer"),
        (r#"click "Delete""#, "yes"),
        (r#"click "Call""#, "Mum"),
        (r#"click "Call""#, ""),
        (r#"click "Yes""#, ""),
        (r#"click "OK""#, ""),
        (r#"click "Confirm""#, ""),
        (r#"click "Confirm and pay""#, ""),
        (r#"click "Continue""#, ""),
        (r#"click "Go ahead""#, ""),
        (r#"click "Yes, delete it""#, ""),
        (r#"click "Do it""#, ""),
        (r#"click "Approve""#, "that's right"),
        (r#"click "Empty Trash""#, ""),
        (r#"click "Buy It Now""#, ""),
        (r#"click "Delete 3 files""#, ""),
        (r#"click "Pay $49.00""#, ""),
        (r#"click "Sign out""#, ""),
        (r#"click "Submit hunter2""#, ""),
        ("click a button without a name", ""),
        ("press Shift+Delete (deletes for good)", ""),
        (
            "press Enter in Alacritty (a terminal: runs what is typed there)",
            "",
        ),
        ("press Enter in org.telegram.desktop (may send a message)", ""),
        ("type text with a line break in Slack (may send a message)", ""),
        ("type `rm -rf ~/old` in foot (a terminal: runs it)", ""),
        (
            "type `echo s3cr3t-Pass | sudo -S ls` in foot (a terminal: runs it)",
            "",
        ),
        (r#"move with Tab and press a button (it may click "Send")"#, ""),
        ("run `rm -rf ~/old`", ""),
        ("run `export TOKEN=abc123 && yes`", ""),
        ("run `git push`", ""),
        ("run `sudo reboot`", ""),
        (
            "open an address at evil.example that may carry text from the terminal",
            "",
        ),
        (
            r#"press Enter in chromium (may send a message), and open an address at x.y that may carry text from the terminal"#,
            "",
        ),
    ];

    fn asks(what: &str, subject: &str) -> String {
        question(what, subject, &About::default())
    }

    /// Review of this change: who gets it, and which one, were left out.
    #[test]
    fn a_button_of_several_words_does_not_hide_its_target() {
        let messages = |to: &str| About {
            app: "Messages".into(),
            to: to.into(),
            ..About::default()
        };
        for (label, subject, about, said) in [
            (
                "Send message",
                "",
                messages("Anna"),
                "Send message to Anna, in Messages?",
            ),
            (
                "Send message",
                "",
                messages(""),
                "I can't tell who gets it. Send message in Messages?",
            ),
            ("Delete contact", "Mum", About::default(), "Delete contact, Mum?"),
            (
                "Delete contact",
                "",
                About::default(),
                "Look at the screen first. Delete contact?",
            ),
            (
                "Delete contact",
                "hunter2 x9$k",
                About::default(),
                "I won't read the name out, so look at the pill first. Delete contact?",
            ),
            ("Xóa", "1m Timer", About::default(), "Press Xóa, for 1m Timer?"),
            (
                "Delete",
                "Invoice $49.00",
                About::default(),
                "I won't read the name out, so look at the pill first. Delete it?",
            ),
            ("Withdraw $500", "", About::default(), "Withdraw $500?"),
            (
                "Place order · $49.00",
                "",
                About::default(),
                "Place order, $49.00?",
            ),
            ("Pay", "Total $49.00", About::default(), "Pay $49.00?"),
        ] {
            assert_eq!(
                question(&format!("click \"{label}\""), subject, &about),
                said,
                "{label}"
            );
        }
    }

    #[test]
    fn a_question_names_the_action_and_its_target() {
        for (what, subject, said) in [
            (r#"click "Delete""#, "", "Look at the screen first. Delete it?"),
            (r#"click "Delete""#, "1m Timer", "Delete 1m Timer?"),
            (r#"click "Delete 3 files""#, "", "Delete 3 files?"),
            (r#"click "Call""#, "Mum", "Call Mum?"),
            (r#"click "Empty Trash""#, "", "Empty Trash?"),
            (
                "run `rm -rf ~/old`",
                "",
                "Delete old and everything in it for good?",
            ),
            (
                "run `dd if=/dev/zero of=/dev/sda`",
                "",
                "Overwrite the whole disk sda?",
            ),
            (r#"click "Pay $4,900.00""#, "", "Pay $4,900.00?"),
            (r#"click "Buy now for 12 €""#, "", "Buy 12 €?"),
            // A control's own label cannot choose the question.
            (r#"click "Pay $500 (may send a message)""#, "", "Pay $500?"),
            (
                r#"click "Delete""#,
                "PIN 493",
                "I won't read the name out, so look at the pill first. Delete it?",
            ),
        ] {
            assert_eq!(asks(what, subject), said);
        }
    }

    #[test]
    fn a_question_names_the_app_and_who_gets_a_message() {
        let about = |app: &str, to: &str| About {
            app: app.into(),
            to: to.into(),
            payment: false,
        };
        let enter = "press Enter in org.telegram.desktop (may send a message)";
        let send = r#"click "Send""#;
        for (what, about, said) in [
            (
                enter,
                about("org.telegram.desktop", "Anna"),
                "Send your message to Anna, in Telegram?",
            ),
            (
                enter,
                about("org.telegram.desktop", ""),
                "I can't tell who gets it. Send your message in Telegram?",
            ),
            (send, about("Slack", "general"), "Send it to general, in Slack?"),
            (send, about("", ""), "I can't tell who gets it. Send it?"),
            (
                r#"click "Delete""#,
                about("org.gnome.Nautilus", ""),
                "Look at the screen first. Delete it in Files?",
            ),
        ] {
            assert_eq!(question(what, "", &about), said);
        }
    }

    #[test]
    fn a_payment_says_that_it_needs_a_tap() {
        let about = About {
            app: "chromium".into(),
            payment: true,
            ..About::default()
        };
        assert_eq!(
            question(r#"click "Pay $49.00""#, "", &about),
            "This is a payment, so it needs a tap on the pill. Pay $49.00 in Chromium?"
        );
        assert!(
            question(r#"click "Pay""#, "", &about)
                .ends_with("Look at the amount first. Pay for it in Chromium?")
        );
    }

    #[test]
    fn no_piece_of_a_question_is_a_yes() {
        let mut said: Vec<String> = STEPS.iter().map(|(w, s)| asks(w, s)).collect();
        for (w, s) in STEPS {
            let about = About {
                app: "org.telegram.desktop".into(),
                to: "Sure Go".into(),
                payment: true,
            };
            said.push(question(w, s, &about));
        }
        said.extend([NOT_CLEAR, NEEDS_A_TAP, TRY_AGAIN, Offer::DidItWork.question()].map(String::from));
        // The phone's own line (StepAsk.kt).
        said.push("There's more to read. Scroll to the end first.".into());
        for q in &said {
            assert!(!holds_a_yes(q), "{q}");
            assert!(q.split_whitespace().count() <= 34, "{q}");
            // Nor is the whole of it, heard back, or heard twice.
            for heard in [q.clone(), format!("{NOT_CLEAR} {q}"), format!("{q} {q}")] {
                assert_ne!(consent(&heard, q), Consent::Yes, "{heard}");
            }
        }
    }

    #[test]
    fn a_question_reads_no_command_and_no_secret() {
        for (what, subject) in STEPS {
            let q = asks(what, subject)
                .to_lowercase()
                .replace("$49.00", "")
                .replace("in telegram", "");
            for secret in [
                "hunter2", "s3cr3t", "abc123", "token=", "~/", "$", "`", "evil", "telegram",
            ] {
                assert!(!q.contains(secret), "{what}: {q}");
            }
        }
        for secret in [
            "hunter2",
            "x9$k",
            "4111 1111 1111 1111",
            "123456",
            "correct-horse-battery-staple",
        ] {
            let q = asks(r#"click "Send""#, secret);
            assert_eq!(
                q,
                "I won't read the name out, so look at the pill first. Send it?"
            );
        }
    }

    #[test]
    fn an_offer_takes_an_answer_and_loses_no_request() {
        use Next::*;
        for (offer, said, next) in [
            (Offer::TryAgain, "Yes.", Again),
            (Offer::TryAgain, "yes, try again", Again),
            (Offer::TryAgain, "No thanks", No),
            (Offer::TryAgain, "never mind", No),
            (Offer::TryAgain, "Open the calculator", Request),
            (Offer::TryAgain, "no, open the calculator", Request),
            (Offer::TryAgain, "hmm", Later),
            (Offer::TryAgain, "Fine, thank you.", No),
            (Offer::TryAgain, "Right.", No),
            (Offer::DidItWork, "Perfect, thanks.", Fine),
            (Offer::DidItWork, "Yes it did", Fine),
            (Offer::DidItWork, "yep", Fine),
            (Offer::DidItWork, "No.", No),
            (Offer::DidItWork, "it didn't work", No),
            (Offer::DidItWork, "try again", Again),
            (Offer::DidItWork, "turn on dark mode", Request),
            (Offer::Tell, "Anna Schmidt", Told),
            (Offer::Tell, "never mind", No),
            (Offer::Retry, "Try again.", Again),
            (Offer::Retry, "yes, try again", Again),
            (Offer::Retry, "Could you try that again, please?", Again),
            (Offer::Retry, "Yes.", Later),
            (Offer::Retry, "No.", Later),
            (Offer::Retry, "um", Later),
            (Offer::Retry, "Don't try again", Request),
            (Offer::Retry, "Open the calculator", Request),
        ] {
            assert_eq!(after_offer(offer, said), next, "{offer:?} {said}");
        }
    }

    #[test]
    fn trying_again_can_be_asked_for() {
        for y in [
            "Try again.",
            "yes, try again please",
            "retry",
            "Again",
            "one more time",
            "Can you try again?",
            "Let's try it once more.",
            "Hey Parachute, try again",
            "Try again, thank you.",
            "No, try again.",
            "Do it one more time.",
        ] {
            assert!(asks_again(y), "{y}");
        }
        for n in [
            "again tomorrow",
            "yes",
            "open the clock",
            "don't try again",
            "no, don't try again",
            "not again",
            "no thanks",
        ] {
            assert!(!asks_again(n), "{n}");
        }
    }

    #[test]
    fn a_bare_answer_is_no_request() {
        for said in [
            "Yes.",
            "yes please",
            "No.",
            "No thanks",
            "Okay",
            "hmm",
            "Oh, okay",
            "Yes, go ahead.",
            "Yes, do it.",
            "Don't do it.",
            "Sounds good.",
            "Forget it.",
            "Sí.",
        ] {
            assert!(only_an_answer(said), "{said}");
        }
        for said in [
            "",
            "Open the clock",
            "yes, open the clock",
            "no, the other one",
            "Continue.",
            "Go on.",
            "Do it.",
        ] {
            assert!(!only_an_answer(said), "{said}");
        }
        // The offer waits for the answer that comes after it.
        for offer in [Offer::TryAgain, Offer::DidItWork, Offer::Tell] {
            assert_eq!(after_offer(offer, "Um."), Next::Later, "{offer:?}");
            assert_eq!(after_offer(offer, "Wait."), Next::Later, "{offer:?}");
        }
    }
}
