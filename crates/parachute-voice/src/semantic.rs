//! Does a transcript sound finished? A check on words, with no model.
//!
//! People pause in the middle of a request, most often right after a word that
//! cannot end one: "search for …", "open the settings app and …", "send a message
//! to …". The pause after a finished request looks the same to an energy detector,
//! but not to a reader. [`completeness`] reads the transcript of what was said up
//! to the pause and answers [`Sense::Incomplete`] (wait longer), [`Sense::Complete`]
//! (end sooner) or [`Sense::Unknown`] (use the normal silence).
//!
//! The rules, in order:
//! 1. A trailing comma, dash or ellipsis: incomplete.
//! 2. The last word (or last two words) cannot end a request: a conjunction, a
//!    preposition, an article, a filler ("um"), or a verb that needs an object
//!    ("open", "search for", "turn on"): incomplete, whatever punctuation the
//!    speech-to-text added.
//! 3. The whole utterance is a known one-word answer or command ("yes", "stop",
//!    "go ahead"): complete.
//! 4. Two or more words ending in a full stop, "!" or "?": complete. Speech-to-text
//!    models that punctuate (Parakeet, Whisper, Scribe) write the stop when the
//!    prosody was final.
//! 5. Anything else: unknown.
//!
//! The lists cover English well and French, Spanish and German lightly. For other
//! languages only rules 1 and 4 apply.

/// How finished a request sounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sense {
    /// It can stand as a request: end the turn after a short silence.
    Complete,
    /// More is coming: wait through a longer pause.
    Incomplete,
    /// No evidence either way.
    Unknown,
}

/// Words that cannot be the last word of a request.
#[rustfmt::skip]
const DANGLING: &[&str] = &[
    // conjunctions
    "and", "or", "but", "then", "so", "because", "if", "when", "while", "plus", "also", "after", "before",
    "until",
    // prepositions
    "to", "for", "in", "on", "at", "of", "with", "from", "into", "onto", "by", "about", "as", "than",
    "called", "named", "saying", "says", "titled", "between", "without", "within", "using", "via",
    // articles and determiners
    "the", "a", "an", "my", "your", "our", "his", "her", "their", "this", "these", "those", "some", "any",
    "every", "each", "another", "which", "what's", "whose",
    // auxiliaries and openers
    "is", "are", "was", "be", "will", "would", "should", "can", "could", "i", "i'm", "i'll", "it's", "let's",
    // verbs that need an object (words that are also common nouns are left out)
    "open", "search", "find", "send", "turn", "make", "create", "write", "click", "press", "rename", "add",
    "launch", "tell", "ask", "google", "put", "get", "give", "enable", "disable", "download", "install",
    "navigate", "visit", "remind", "compose", "compute", "calculate", "delete", "rename", "paste",
    // fillers
    "um", "uh", "er", "erm", "uhm", "hmm", "mm", "eh",
    // French
    "et", "ou", "mais", "puis", "de", "du", "des", "le", "la", "les", "un", "une", "pour", "dans", "sur",
    "avec", "à", "au", "aux", "ouvre", "cherche", "euh",
    // Spanish
    "y", "o", "pero", "el", "los", "las", "una", "para", "con", "por", "en", "abre", "busca",
    // German
    "und", "oder", "aber", "dann", "der", "die", "das", "ein", "eine", "für", "mit", "auf", "zu", "öffne",
    "suche", "äh", "ähm",
];

/// Two-word endings that cannot end a request.
const DANGLING_PAIRS: &[&str] = &[
    "turn on",
    "turn off",
    "switch on",
    "switch off",
    "search for",
    "look for",
    "look up",
    "go to",
    "set to",
    "change to",
    "switch to",
    "such as",
    "a message",
    "an email",
    "plan first",
    "plan 1st",
    "you know",
    "i mean",
    "let's see",
    "let me",
    "i want",
    "i need",
    "how about",
    "what about",
    "and then",
    "sort by",
    "log in",
    "sign in",
];

/// Whole utterances that are complete however short.
const WHOLE: &[&str] = &[
    "yes",
    "yeah",
    "yep",
    "yup",
    "sure",
    "ok",
    "okay",
    "no",
    "nope",
    "go",
    "go ahead",
    "do it",
    "go on",
    "continue",
    "stop",
    "cancel",
    "abort",
    "never mind",
    "nevermind",
    "wait",
    "undo",
    "thanks",
    "thank you",
    "correct",
    "right",
    "sounds good",
    "that's right",
    "that's it",
    "oui",
    "non",
    "sí",
    "si",
    "ja",
    "nein",
];

/// Lower case, apostrophes unified, punctuation dropped, words split.
fn words(text: &str) -> Vec<String> {
    text.replace('’', "'")
        .to_lowercase()
        .split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .map(|w| w.trim_matches('\'').to_string())
        .filter(|w| !w.is_empty())
        .collect()
}

/// Judge the transcript of what was said up to a pause.
pub fn completeness(text: &str) -> Sense {
    let trimmed = text.trim().trim_end_matches(['"', '\'', '”', '’', ')', ' ']);
    let w = words(trimmed);
    let Some(last) = w.last() else {
        return Sense::Unknown;
    };
    if trimmed.ends_with([',', '-', '–', '—', '…', ':', ';']) || trimmed.ends_with("...") {
        return Sense::Incomplete;
    }
    let whole = w.join(" ");
    if WHOLE.contains(&whole.as_str()) || crate::utterance::is_stop(text) {
        return Sense::Complete;
    }
    // "Plan first" as speech recognition may write it. Only alone: "open plan 1" is a request.
    let opening = ["hey", "ok", "okay", "please", "parachute", "and", "so"];
    let said = w.iter().position(|x| !opening.contains(&x.as_str())).unwrap_or(0);
    if ["plan 1", "plan one"].contains(&w[said..].join(" ").as_str()) {
        return Sense::Incomplete;
    }
    if DANGLING.contains(&last.as_str()) {
        return Sense::Incomplete;
    }
    if w.len() >= 2 {
        let pair = format!("{} {}", w[w.len() - 2], last);
        if DANGLING_PAIRS.contains(&pair.as_str()) {
            return Sense::Incomplete;
        }
    }
    if w.len() >= 2 && trimmed.ends_with(['.', '!', '?', '。', '！', '？']) {
        return Sense::Complete;
    }
    Sense::Unknown
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dangling_endings_are_incomplete_whatever_the_punctuation() {
        for s in [
            "search for",
            "Search for.",
            "Open the settings app and",
            "Open the settings app and.",
            "send a message to",
            "Turn on",
            "open",
            "Open.",
            "What's the weather in",
            "I want to, um",
            "open Firefox,",
            "Plan first:",
            "Plan 1.",
            "Plan 1st.",
            "Okay, plan 1.",
            "rename the folder…",
            "Ouvre les",
        ] {
            assert_eq!(completeness(s), Sense::Incomplete, "{s}");
        }
    }

    #[test]
    fn finished_requests_and_short_answers_are_complete() {
        for s in [
            "Open the settings app.",
            "What's the weather in Hanoi tomorrow?",
            "Yes.",
            "go ahead",
            "Stop!",
            "Okay, cancel that.",
            "Turn on dark mode.",
            "Open plan 1.",
        ] {
            assert_eq!(completeness(s), Sense::Complete, "{s}");
        }
    }

    #[test]
    fn no_evidence_is_unknown() {
        for s in ["", "open Firefox", "Firefox.", "dark mode", "[BLANK_AUDIO]"] {
            assert_eq!(completeness(s), Sense::Unknown, "{s}");
        }
    }
}
