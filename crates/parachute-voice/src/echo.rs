//! Parachute must not take its own voice for a request.
//!
//! The microphone stays open while Parachute speaks, so the user can talk over it
//! (barge-in). Without headphones the microphone then hears the speakers, and the
//! speech-to-text writes down what Parachute just said. There is no echo canceller
//! here; the check is on words: [`strip`] removes from a transcript the runs of
//! words Parachute spoke in the last seconds. What is left is what the user said;
//! if nothing is left, the recording was only echo and is dropped without a word.
//!
//! A run must be at least three words long to be removed from the middle of a
//! transcript, two at its start or end, and a transcript that is wholly a piece of
//! what was spoken is removed whatever its length ("On it."). Words match when they
//! are equal or, for words of five letters or more, one edit apart, because
//! speech-to-text of a loudspeaker is not exact.

/// Lower-case words without punctuation.
fn words(text: &str) -> Vec<String> {
    text.replace('’', "'")
        .to_lowercase()
        .split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// Equal, or one edit apart for longer words.
fn same(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.len().min(b.len()) < 5 || a.len().abs_diff(b.len()) > 1 {
        return false;
    }
    // One substitution, insertion or deletion.
    let (short, long) = if a.len() <= b.len() { (&a, &b) } else { (&b, &a) };
    let mut i = 0;
    while i < short.len() && short[i] == long[i] {
        i += 1;
    }
    if short.len() == long.len() {
        short[i + 1..] == long[i + 1..]
    } else {
        short[i..] == long[i + 1..]
    }
}

/// The length of the longest run starting at `heard[i]` that also occurs in `said`.
fn run_at(heard: &[String], i: usize, said: &[String]) -> usize {
    let mut best = 0;
    for j in 0..said.len() {
        let mut n = 0;
        while i + n < heard.len() && j + n < said.len() && same(&heard[i + n], &said[j + n]) {
            n += 1;
        }
        best = best.max(n);
    }
    best
}

/// Remove from `heard` what is an echo of `said` (everything Parachute spoke while
/// the recording ran, joined). Returns the user's own words, in their original
/// spelling; empty when the recording was only echo.
pub fn strip(heard: &str, said: &str) -> String {
    let said_w = words(said);
    if said_w.is_empty() {
        return heard.trim().to_string();
    }
    // Keep the original tokens so the result reads as it was written.
    let tokens: Vec<&str> = heard.split_whitespace().collect();
    let heard_w: Vec<String> = tokens.iter().map(|t| words(t).join("")).collect();
    let mut keep = vec![true; tokens.len()];
    let mut i = 0;
    while i < heard_w.len() {
        if heard_w[i].is_empty() {
            i += 1;
            continue;
        }
        let n = run_at(&heard_w, i, &said_w);
        let at_edge = i == 0 || i + n == heard_w.len();
        let whole = n == heard_w.len();
        if whole || n >= 3 || (n >= 2 && at_edge) {
            keep[i..i + n].iter_mut().for_each(|k| *k = false);
            i += n;
        } else {
            i += 1;
        }
    }
    let left: Vec<&str> = tokens
        .iter()
        .zip(&keep)
        .filter(|(_, k)| **k)
        .map(|(t, _)| *t)
        .collect();
    if !left.iter().any(|t| t.chars().any(char::is_alphanumeric)) {
        return String::new();
    }
    left.join(" ")
}

/// The share (0..1) of the words of `heard` that also occur in `said`, in any
/// order. For a recording made wholly while Parachute spoke: a high share means the
/// microphone heard the speakers, even when the speech-to-text scrambled the order.
pub fn shared(heard: &str, said: &str) -> f32 {
    let (h, s) = (words(heard), words(said));
    if h.is_empty() {
        return 0.0;
    }
    let hits = h.iter().filter(|w| s.iter().any(|x| same(w, x))).count();
    hits as f32 / h.len() as f32
}

/// A looser match for a recording that is still running: the last word may be cut
/// in half and the speakers blur endings ("stat", "static" for "status").
fn alike(a: &str, b: &str) -> bool {
    same(a, b) || a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count() >= 4
}

/// True when a transcript made while Parachute speaks shows the user talking over
/// it: a stop word, or at least two words Parachute did not say. One stray word is
/// not enough: speech-to-text of a loudspeaker, cut in mid-word, invents one easily.
pub fn talked_over(heard: &str, said: &str) -> bool {
    let left = strip(heard, said);
    if left.is_empty() {
        return false;
    }
    if crate::utterance::is_stop(&left) {
        return true;
    }
    let s = words(said);
    let foreign = words(&left)
        .iter()
        .filter(|w| !s.iter().any(|x| alike(w, x)))
        .count();
    foreign >= 2
}

/// True when `heard` holds nothing but an echo of `said`.
pub fn is_echo(heard: &str, said: &str) -> bool {
    !heard.trim().is_empty() && strip(heard, said).is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn our_own_words_are_removed() {
        assert_eq!(strip("On it.", "On it."), "");
        assert_eq!(strip("on it", "On it. Done. Dark theme is on."), "");
        assert_eq!(strip("Done. Dark theme is on.", "Done. Dark theme is on."), "");
        // A piece from the middle, heard a little wrong.
        assert_eq!(strip("dark themes is on", "Done. Dark theme is on."), "");
        assert!(is_echo("Okay.", "Okay."));
        assert!(!is_echo("", "Okay."));
    }

    #[test]
    fn the_users_words_stay() {
        // Talking over the answer: the echo is at the start, the request follows.
        assert_eq!(
            strip(
                "Done. The folder is open. Now open the files app.",
                "Done. The folder is open."
            ),
            "Now open the files app."
        );
        // Shared single words are not echo.
        assert_eq!(
            strip("open the files app", "Done. The folder is open."),
            "open the files app"
        );
        assert_eq!(strip("stop", "On it."), "stop");
        assert_eq!(strip("yes do it", "I'll open Settings. Okay?"), "yes do it");
        // Nothing was spoken: nothing to strip.
        assert_eq!(strip(" open files ", ""), "open files");
    }

    #[test]
    fn scrambled_echo_shares_its_words() {
        assert!(shared("the folder done is open", "Done. The folder is open.") > 0.9);
        assert!(shared("open the files app", "Done. The folder is open.") < 0.6);
        assert_eq!(shared("", "x"), 0.0);
    }

    #[test]
    fn one_misheard_word_is_not_the_user() {
        let said = "Done. Run Git status in the terminal.";
        assert!(!talked_over("Done. Run git static", said));
        assert!(!talked_over("done run git stat", said));
        assert!(!talked_over("Done. Run Git status in the", said));
        assert!(talked_over("Done. Run git status open the calculator", said));
        assert!(talked_over("done run stop", said));
        assert!(talked_over("Stop.", said));
        assert!(!talked_over("", said));
    }

    #[test]
    fn near_matches_need_long_words() {
        assert!(same("theme", "themes"));
        assert!(same("folder", "folded"));
        assert!(!same("on", "in"));
        assert!(!same("open", "oven"));
    }
}
