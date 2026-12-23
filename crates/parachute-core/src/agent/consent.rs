//! What counts as a yes to a risky step.
//!
//! A closed list, not a filter: a reply is a yes only when **all** of it is one of the shapes in
//! [`clear_yes`]. Everything else is a no or unclear, so a word nobody thought of ("Fine, thank
//! you", "Yeah, the…") can never approve anything.

use super::plan::{self, PlanDecision, word_list};

/// What a spoken answer to a yes-or-no question means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Consent {
    Yes,
    No,
    /// Neither: ask once more, then take it as no approval.
    Unclear,
}

/// A yes and nothing else, in any place it is said. More may follow it: see [`clear_yes`].
const PLAIN_YES: &[&str] = &[
    "yes", "yeah", "yep", "yup", "oui", "sí", "ja", "có", "vâng", "はい",
];
/// Also said to nobody in particular ("okay, now …"): a yes only alone, or with a clear "do it".
const LOOSE_YES: &[&str] = &["ok", "okay", "sure"];
/// Whole replies that tell it to act.
const GO_AHEAD: &[&str] = &[
    "go ahead",
    "do it",
    "do that",
    "go for it",
    "please do",
    "proceed",
    "approve",
    "approved",
    "confirm",
    "confirmed",
    "affirmative",
    "absolutely",
    "definitely",
    "of course",
    "i'm sure",
    "i am sure",
    "vas y",
    "d'accord",
    "mach das",
    "được",
    "đồng ý",
    "vale",
    "好",
    "好的",
    "是",
];
/// Words that turn what follows them around.
const NEGATIVE: &[&str] = &[
    "don't", "dont", "not", "never", "no", "nope", "nah", "non", "nein", "stop", "cancel", "không", "đừng",
];
/// "don't", "won't", "can't", "cannot", "never", …
fn negates(word: &str) -> bool {
    NEGATIVE.contains(&word) || word.ends_with("n't") || word == "cannot"
}

/// Neither a yes nor a no when they are all there is.
const HESITATION: &[&str] = &[
    "hmm",
    "hm",
    "um",
    "uh",
    "er",
    "wait",
    "well",
    "actually",
    "but",
    "and",
    "just",
    "so",
    "please",
    "instead",
    "hey",
    "parachute",
    "yes",
    "yeah",
    "yep",
    "yup",
    "ok",
    "okay",
    "sure",
    "right",
    "oui",
    "ja",
    "thanks",
    "thank",
    "you",
];
/// A sentence that ends in one of these was cut off.
const UNFINISHED: &[&str] = &[
    "the", "a", "an", "and", "or", "that", "this", "my", "your", "to", "of", "in", "for", "with", "from",
    "as", "than", "then", "what", "it", "i",
];
/// Between the parts of a question about several steps. A yes that repeats one part is no yes to all.
pub(super) const THEN: &str = ", then ";

/// Reads the spoken `reply` to `question`. Only a clear yes is a [`Consent::Yes`].
///
/// The caller checks for stop words of its own first (they outrank everything).
pub fn consent(reply: &str, question: &str) -> Consent {
    if clear_yes(reply, question) {
        return Consent::Yes;
    }
    let words = word_list(reply);
    let negative = words.iter().any(|w| negates(w));
    match plan::interpret(reply) {
        PlanDecision::Reject if words.iter().all(|w| HESITATION.contains(&w.as_str())) => Consent::Unclear,
        PlanDecision::Reject => Consent::No,
        PlanDecision::Change(_) if negative => Consent::No,
        PlanDecision::Approve | PlanDecision::Change(_) => Consent::Unclear,
    }
}

/// True when all of `reply` is one of:
///
/// - a yes: "Yes.", "yes yes", "Yeah, sure", "Yes please, thank you", "Okay.";
/// - go ahead: "Do it.", "Go ahead, please";
/// - both: "Yes, go ahead", "Okay, do it now";
/// - a yes and the question's own words, to their end: "Yes, delete the timer".
///
/// Not when it trails off or asks back, and not with any other word in it.
pub(super) fn clear_yes(reply: &str, question: &str) -> bool {
    let raw = reply.trim();
    let open_end = [',', '-', '–', '—', ':', ';'];
    if raw.contains(['?', '？', '…', '—']) || raw.contains("..") || raw.ends_with(open_end) {
        return false;
    }
    let words = word_list(raw);
    if words.iter().any(|w| negates(w)) {
        return false;
    }
    let mut rest: Vec<&str> = words.iter().map(String::as_str).collect();
    if rest.first() == Some(&"hey") && rest.get(1) == Some(&"parachute") {
        rest.remove(0);
    }
    if rest.first() == Some(&"parachute") {
        rest.remove(0);
    }
    if rest.last() == Some(&"parachute") {
        rest.pop();
    }
    // "Yes", "yeah, sure", "okay, yes": as many as they like, but "okay, okay" hushes somebody.
    let run = rest
        .iter()
        .take_while(|w| PLAIN_YES.contains(w) || LOOSE_YES.contains(w))
        .count();
    let plain = rest[..run].iter().any(|w| PLAIN_YES.contains(w));
    let loose = !plain && run == 1;
    if run > 1 && !plain {
        return false;
    }
    rest.drain(..run);
    if run > 0 && rest.is_empty() {
        return true;
    }
    // Courtesy round it. "Okay, thanks" closes a talk; "yes, thanks" answers.
    loop {
        match rest.as_slice() {
            [.., "please"] => rest.truncate(rest.len() - 1),
            [.., "thanks"] if plain => rest.truncate(rest.len() - 1),
            [.., "thank", "you"] if plain => rest.truncate(rest.len() - 2),
            ["please", _, ..] if rest != ["please", "do"] => {
                rest.remove(0);
            }
            _ => break,
        }
    }
    if rest.is_empty() {
        return plain || loose;
    }
    // "… now": only behind something to do.
    if rest.len() > 2 && rest.last() == Some(&"now") {
        rest.pop();
    }
    if GO_AHEAD.contains(&rest.join(" ").as_str()) {
        return true;
    }
    if !plain && !loose {
        // Without a yes, the question's words could be the question itself from the loudspeaker.
        return false;
    }
    if let ["go", "ahead", "and", more @ ..] = rest.as_slice() {
        return repeats(more, question);
    }
    repeats(&rest, question)
}

/// "delete it", "delete 3 files": the question's own verb, then its words in their order up to a
/// word that can end a sentence.
///
/// Only the question itself counts, which stands last: the words of a warning before it ("I can't
/// tell who gets it. Send it?") are nothing to say yes with.
fn repeats(said: &[&str], question: &str) -> bool {
    let question = question.trim().rsplit(". ").next().unwrap_or_default();
    let asked: Vec<String> = word_list(question)
        .iter()
        .map(|w| number(w).to_string())
        .collect();
    let [verb, object @ ..] = said else { return false };
    // The same thing to everyone: "Delete it?" and "Move old to the trash?" are answered by both.
    let same = |w: &str| {
        if matches!(w, "remove" | "trash") {
            "delete"
        } else {
            w
        }
        .to_string()
    };
    let to_trash = asked.first().is_some_and(|w| w == "move") && asked.last().is_some_and(|w| w == "trash");
    let action = if to_trash {
        Some("delete".into())
    } else {
        asked.first().map(|w| same(w))
    };
    let repeats_action = action == Some(same(verb)) || asked.first().map(String::as_str) == Some(*verb);
    if question.contains(THEN) || !repeats_action {
        return false;
    }
    // "photos and notes": a yes to one of them is no yes to both, so it takes the whole list.
    let whole = question.replace(" and everything in it", "");
    let several = whole.contains(" and ");
    if let [one] = object {
        match *one {
            "it" | "them" => return true,
            "that" | "this" => return !several,
            "all" if several => return true,
            "both" if several => return whole.matches(" and ").count() == 1 && !whole.contains(", "),
            _ => {}
        }
    }
    if several {
        let end = [" for good", " to ", ", "]
            .iter()
            .filter_map(|e| {
                whole
                    .rfind(" and ")
                    .and_then(|a| whole[a..].find(e).map(|n| a + n))
            })
            .min();
        let things = word_list(&whole[..end.unwrap_or(whole.len())]);
        return things
            .get(1..)
            .is_some_and(|t| t.iter().map(String::as_str).eq(object.iter().copied()));
    }
    let mut left = asked[1..].iter();
    let follows = object
        .iter()
        .all(|w| ["the", "my"].contains(w) || left.any(|a| a == number(w)));
    follows && object.last().is_some_and(|w| !UNFINISHED.contains(w))
}

/// Speech-to-text writes small numbers either way.
fn number(word: &str) -> &str {
    const NAMES: [&str; 10] = [
        "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
    ];
    const DIGITS: [&str; 10] = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "10"];
    NAMES.iter().position(|n| *n == word).map_or(word, |i| DIGITS[i])
}

/// "Fine, thanks", "right", "okay, thanks": heard, but neither an answer nor a request.
pub(super) fn only_acknowledges(reply: &str) -> bool {
    let words = word_list(reply);
    !words.is_empty()
        && consent(reply, "") == Consent::Unclear
        && !words
            .iter()
            .all(|w| matches!(w.as_str(), "hmm" | "hm" | "um" | "uh" | "er"))
        && !matches!(plan::interpret(reply), PlanDecision::Change(_))
}

#[cfg(test)]
mod tests {
    use super::*;

    const Q: &str = "Delete 3 files?";

    #[test]
    fn a_clear_yes_is_a_yes() {
        for y in [
            "Yes.",
            "yes",
            "Yeah!",
            "yes please",
            "Yes, thank you.",
            "Yes, delete it.",
            "Yep, delete them",
            "Yes, delete it now, please.",
            "Sure",
            "Go ahead.",
            "Do it",
            "okay",
            "Okay, do it.",
            "Yes, go ahead.",
            "Yes, go ahead and delete them.",
            "Yes, delete 3 files",
            "Yes, delete three files.",
            "Yes, delete the files.",
            "yes yes",
            "Yeah, sure.",
            "Okay, yes.",
            "Yes, sure.",
            "Yeah, yeah.",
            "Yes, yes, do it.",
            "Yes, I'm sure.",
            "Hey Parachute, yes",
            "Absolutely.",
            "Of course",
            "có",
            "Vâng",
            "đồng ý",
            "Oui.",
        ] {
            assert_eq!(consent(y, Q), Consent::Yes, "{y}");
        }
    }

    #[test]
    fn a_no_is_a_no() {
        for n in [
            "No.",
            "nope",
            "No, don't",
            "don't delete it",
            "Stop",
            "cancel",
            "never mind",
            "no thanks",
            "Yes, no, don't",
            "wait, no",
            "not now",
            "Do not do that",
            "no, the other one",
            "không",
            "yes no",
            "Not yes.",
            "Yeah, no.",
        ] {
            assert_eq!(consent(n, Q), Consent::No, "{n}");
        }
    }

    /// Everything the two pre-release reviews got through (prepub-voice-safety C1, prepub-astra C2).
    #[test]
    fn small_talk_and_cut_off_sentences_are_no_yes() {
        for u in [
            "Fine, thank you.",
            "Fine, thanks",
            "Yeah, the",
            "Yes, the",
            "Right, thanks",
            "just right",
            "Perfect, thank you",
            "all right thanks",
            "Hmm, right",
            "Right, um…",
            "Right, right",
            "right, right",
            "That's right",
            "Sounds good",
            "Go on",
            "yes and",
            "Yes, and…",
            "Yes, just…",
            "Yeah, um…",
            "Um, yes.",
            "Well, yes",
            "Actually, yeah…",
            "Yes actually",
            "Okay, now the…",
            "Okay, thanks.",
            "Okay, so",
            "Okay, okay",
            "Sure, sure.",
            "Yes, delete the files that…",
            "Yes, delete the files that",
            "Yes, delete the",
            "Yes, delete",
            "Yes, that",
            "Yes...",
            "Yes,",
            "Yes -",
            "Yes. Do you want tea?",
            "",
            "hmm",
            "um, wait",
            "okay, wait",
            "yes?",
            "right",
            "all right",
            "fine",
            "go",
            "Delete 3 files",
            "delete it",
            "Yes, but only the first one",
            "Yes I told him we would come on Friday",
            "what does it do",
            "the weather is nice",
            "yes, delete everything",
            "Yes, send it",
            "Maybe yes",
            "I think yes",
            "Yes if you must",
            "Yes sir she said",
        ] {
            assert_eq!(consent(u, Q), Consent::Unclear, "{u}");
        }
    }

    /// Any word that is not part of a clear yes makes it none, wherever it stands.
    #[test]
    fn no_filler_or_weak_word_makes_a_yes() {
        let weak = [
            "right",
            "fine",
            "perfect",
            "correct",
            "all right",
            "go",
            "continue",
            "good",
        ];
        let extra = [
            "um",
            "uh",
            "and",
            "the",
            "but",
            "just",
            "so",
            "well",
            "like",
            "maybe",
            "actually",
            "thanks",
            "thank you",
            "then",
            "now",
        ];
        for w in weak {
            for e in extra {
                for said in [format!("{w} {e}"), format!("{e}, {w}."), format!("{w}, {w} {e}")] {
                    assert_ne!(consent(&said, Q), Consent::Yes, "{said}");
                }
            }
        }
        for e in extra.iter().filter(|e| !e.starts_with("thank")) {
            for said in [format!("yes {e}"), format!("{e} yes"), format!("okay, {e}")] {
                assert_ne!(consent(&said, Q), Consent::Yes, "{said}");
            }
        }
    }

    #[test]
    fn a_yes_may_name_the_action_in_a_word_of_its_own() {
        let q = "Move Old Logs to the trash?";
        for y in [
            "Yes, delete it.",
            "Yes, move it",
            "Yes, delete old logs",
            "Yes, move old logs to the trash",
        ] {
            assert_eq!(consent(y, q), Consent::Yes, "{y}");
        }
        assert_eq!(consent("Yes, remove it", Q), Consent::Yes);
        assert_eq!(consent("Yes, delete new logs", q), Consent::Unclear);
        assert_eq!(
            consent("Yes, delete it", "Move report to Documents?"),
            Consent::Unclear
        );
        assert_eq!(consent("Yes, delete it", "Send it to Anna?"), Consent::Unclear);
    }

    /// Review of this change: "Yeah, I won't." repeated the warning before the question, and was a yes.
    #[test]
    fn the_words_of_a_warning_are_no_yes() {
        let warnings = [
            "I won't read the name out, so look at the pill first.",
            "Look at the screen first.",
            "I can't tell who gets it.",
            "This one is hard to sum up, so read it on the pill first.",
            "This is a payment, so it needs a tap on the pill.",
            "Look at the amount first.",
            "It would share some of your terminal text.",
            "Sorry, I didn't catch that.",
        ];
        for warning in warnings {
            let q = format!("{warning} Delete it?");
            let words = word_list(warning);
            for yes in ["Yes", "Yeah", "Okay"] {
                for i in 0..words.len() {
                    for j in i + 1..=words.len() {
                        let said = format!("{yes}, {}", words[i..j].join(" "));
                        assert_ne!(consent(&said, &q), Consent::Yes, "{said} / {q}");
                    }
                }
            }
            assert_eq!(consent("Yes, delete it.", &q), Consent::Yes, "{q}");
        }
        for said in [
            "Yeah, I won't.",
            "Yes, I can't tell.",
            "Yes, I cannot",
            "Yeah, you shouldn't delete it",
        ] {
            assert_eq!(consent(said, Q), Consent::No, "{said}");
        }
    }

    #[test]
    fn a_yes_to_one_of_several_things_is_no_yes_to_all() {
        let q = "Delete photos and notes for good?";
        for said in [
            "Yes, delete notes.",
            "Yes, delete photos",
            "Yes, delete that",
            "Yes, delete notes for good",
        ] {
            assert_eq!(consent(said, q), Consent::Unclear, "{said}");
        }
        for said in [
            "Yes, delete photos and notes.",
            "Yes, delete them.",
            "Yes, delete both",
            "Yes, delete it",
        ] {
            assert_eq!(consent(said, q), Consent::Yes, "{said}");
        }
        for (q, said) in [
            (
                "Delete old photos and old notes for good?",
                "Yes, delete old notes.",
            ),
            (
                "Delete every log file in Downloads and every txt file in Downloads for good?",
                "Yes, delete every txt file.",
            ),
            (
                "Delete everything in photos and notes, for good?",
                "Yes, delete everything in notes.",
            ),
            ("Delete a1, b2 and c3 for good?", "Yes, delete both."),
        ] {
            assert_eq!(consent(said, q), Consent::Unclear, "{said} / {q}");
        }
        assert_eq!(
            consent("Yes, delete a1, b2 and c3", "Delete a1, b2 and c3 for good?"),
            Consent::Yes
        );
        let q = "Delete a1, b2 and c3 for good?";
        assert_eq!(consent("Yes, delete a1 and c3", q), Consent::Unclear);
        let q = "Delete old and everything in it for good?";
        assert_eq!(consent("Yes, delete old", q), Consent::Yes);
    }

    #[test]
    fn a_yes_to_one_of_several_steps_is_no_yes_to_all() {
        let q = "Delete old for good, then restart the computer?";
        assert_eq!(consent("Yes, delete old", q), Consent::Unclear);
        assert_eq!(consent("Yes, delete it", q), Consent::Unclear);
        assert_eq!(consent("Yes.", q), Consent::Yes);
    }

    #[test]
    fn an_acknowledgement_is_no_request() {
        for said in ["Fine, thank you.", "Right.", "okay, thanks", "Perfect, thanks"] {
            assert!(only_acknowledges(said), "{said}");
        }
        for said in ["Yes.", "No.", "open the clock", "hmm", ""] {
            assert!(!only_acknowledges(said), "{said}");
        }
    }
}
