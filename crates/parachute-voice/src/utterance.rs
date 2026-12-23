// SPDX-License-Identifier: MIT
// Ported to Rust from freefall 67d3757, src/freefall/audio/utterance.py,
// Copyright (c) 2026 Freefall contributors. Changed: the polite words list
// names Parachute instead of Freefall; numbers in brackets stay; NFD folding is limited to Latin accents
// (no Unicode tables in std). See NOTICE at the repository root.

//! What a recording asks for, before anything is planned.
//!
//! - [`heard_speech`]: false for silence, so nothing is transcribed (or sent to a
//!   cloud speech service) for a recording without one loud enough moment.
//! - [`clean_transcript`]: drops the tags speech-to-text writes for noise
//!   (`[BLANK_AUDIO]`, `(coughing)`, `♪`).
//! - [`is_stop`]: true when the whole utterance is a stop word ("stop", "arrête",
//!   "توقف" ...). "stop the timer" stays a task.
//! - [`stops_work`]: the looser test for what is said while Parachute works.

use crate::pcm::rms_dbfs;

/// Quieter than this in every 30 ms window: digital or near silence. Far below
/// speech from any microphone (about -40 to -15 dBFS).
pub const SILENCE_DBFS: f32 = -55.0;

/// True when some 30 ms window of `pcm` is louder than [`SILENCE_DBFS`].
pub fn heard_speech(pcm: &[i16], rate: u32) -> bool {
    let step = ((rate as usize) * 30 / 1000).max(1);
    pcm.chunks(step).any(|w| rms_dbfs(w) > SILENCE_DBFS)
}

/// Whether `inside`, found between brackets or stars, is a tag for a noise
/// ("BLANK_AUDIO", "laughs") and not something that was said ("415", "2 + 3").
fn is_tag(inside: &str) -> bool {
    !inside.chars().any(|c| {
        c.is_numeric() || (c.is_ascii_punctuation() && !matches!(c, '.' | ',' | '\'' | '-' | '_' | '!' | '?'))
    })
}

/// The spoken words only; "" when the transcript holds nothing but noise tags.
pub fn clean_transcript(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(ch) = rest.chars().next() {
        let after = &rest[ch.len_utf8()..];
        let close = match ch {
            '[' => Some(']'),
            '(' => Some(')'),
            '*' => Some('*'),
            _ => None,
        };
        // An unclosed bracket is not a tag, nor is one that touches the word before
        // it ("print(x)"), nor are stars with space inside ("2 * n * m").
        let tag = close
            .and_then(|c| after.split_once(c))
            .filter(|(inside, _)| is_tag(inside))
            .filter(|(inside, _)| {
                if ch == '*' {
                    !inside.is_empty() && inside.trim() == *inside
                } else {
                    !out.ends_with(char::is_alphanumeric)
                }
            });
        if let Some((_, after_tag)) = tag {
            out.push(' ');
            rest = after_tag;
            continue;
        }
        out.push(if matches!(ch, '♪' | '♫') { ' ' } else { ch });
        rest = after;
    }
    if !out.chars().any(char::is_alphanumeric) {
        return String::new();
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Fold the accents freefall's NFD step removes from Latin letters.
fn fold(ch: char) -> char {
    match ch {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'ç' => 'c',
        'è' | 'é' | 'ê' | 'ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        'ñ' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' => 'o',
        'ù' | 'ú' | 'û' | 'ü' => 'u',
        // Arabic short vowels and shadda (combining marks).
        '\u{064B}'..='\u{0652}' => '\u{0}',
        c => c,
    }
}

/// Lower case, no punctuation except ' and -, no accents, single spaces.
fn norm(text: &str) -> String {
    let lower = text.replace('’', "'").to_lowercase();
    let mut latin = false;
    let s: String = lower
        .chars()
        .filter(|c| {
            // An accent written as a mark of its own after a Latin letter.
            if ('\u{0300}'..='\u{036F}').contains(c) {
                return !latin;
            }
            latin = c.is_ascii_alphabetic();
            true
        })
        .map(fold)
        .filter(|&c| c != '\u{0}')
        .map(|c| {
            if c.is_ascii_punctuation() && c != '\'' && c != '-'
                || matches!(c, '。' | '、' | '！' | '？' | '،' | '؟' | '¡' | '¿' | '…')
            {
                ' '
            } else {
                c
            }
        })
        .collect();
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_matches(|c| c == ' ' || c == '\'' || c == '-')
        .to_string()
}

const STOP_WORDS: &[&str] = &[
    // English
    "stop",
    "stop it",
    "stop now",
    "stop that",
    "stop stop",
    "cancel",
    "cancel that",
    "cancel it",
    "abort",
    "halt",
    "never mind",
    "nevermind",
    "freeze",
    // French
    "arrête",
    "arrete",
    "arrêtez",
    "arretez",
    "arrête-toi",
    "arrête toi",
    "arrête ça",
    "stoppe",
    "annule",
    "annuler",
    // Spanish, Portuguese
    "para",
    "pare",
    "detente",
    "alto",
    "cancela",
    "basta",
    "parar",
    // German
    "stopp",
    "abbrechen",
    "aufhören",
    "hör auf",
    // Arabic
    "توقف",
    "وقف",
    "قف",
    "أوقف",
    "اوقف",
    "كفى",
    "إلغاء",
    "الغاء",
    "ألغ",
    "الغ",
    // Hindi, Chinese, Japanese, Korean, Russian
    "रुको",
    "बंद करो",
    "रुक जाओ",
    "停",
    "停止",
    "停下",
    "别动",
    "取消",
    "止めて",
    "やめて",
    "ストップ",
    "止まれ",
    "멈춰",
    "그만",
    "정지",
    "стоп",
    "остановись",
    "хватит",
    "отмена",
    // Vietnamese
    "dừng",
    "dừng lại",
    "dừng ngay",
    "ngừng",
    "ngừng lại",
    "thôi",
    "hủy",
    "huỷ",
    "hủy bỏ",
];

/// Words around a stop that do not change it: "wait, stop", "stop the task right now".
const AROUND_STOP: &[&str] = &[
    "wait",
    "no",
    "oh",
    "hey",
    "ok",
    "okay",
    "please",
    "parachute",
    "just",
    "now",
    "right",
    "immediately",
    "it",
    "this",
    "that",
    "everything",
    "all",
    "the",
    "task",
    "work",
    "working",
    "doing",
    "what",
    "you're",
    "you",
    "are",
    "attends",
    "non",
    "maintenant",
    "nein",
    "warte",
    "jetzt",
    "espera",
    "ya",
    "không",
    "đi",
    "ngay",
    "lại",
];

/// Words that turn a stop around: "don't stop".
const NOT_A_STOP: &[&str] = &["don't", "dont", "not", "never", "without", "đừng"];

/// Stop words that begin or end ordinary sentences too ("para" is also "for"): they count only
/// as a whole utterance.
const WEAK_STOPS: &[&str] = &["para", "pare", "alto", "freeze", "thôi", "قف"];

/// The most words a stop in the middle of the work may have.
const STOP_WORDS_MAX: usize = 6;

const POLITE: &[&str] = &[
    "hey",
    "ok",
    "okay",
    "please",
    "parachute",
    "s'il te plait",
    "por favor",
    "bitte",
    "من فضلك",
];

fn strip_polite(mut s: &str) -> &str {
    loop {
        let before = s;
        for p in POLITE {
            if let Some(rest) = s.strip_prefix(p).and_then(|r| r.strip_prefix(' ')) {
                s = rest;
            }
            if let Some(rest) = s.strip_suffix(p).and_then(|r| r.strip_suffix(' ')) {
                s = rest;
            }
        }
        if s == before {
            return s.trim();
        }
    }
}

/// True when the whole utterance is a stop word.
pub fn is_stop(text: &str) -> bool {
    let n = norm(&clean_transcript(text));
    let s = strip_polite(&n);
    let is_word = |w: &str| STOP_WORDS.iter().any(|x| norm(x) == w);
    if is_word(s) {
        return true;
    }
    // "stop, stop" / "arrête arrête"
    let parts: Vec<&str> = s.split(' ').collect();
    (2..=3).contains(&parts.len()) && parts.iter().all(|p| *p == parts[0]) && is_word(parts[0])
}

/// What closes the assistant without being a stop word.
const GOODBYES: &[&str] = &[
    "goodbye",
    "good bye",
    "bye",
    "bye bye",
    "that's all",
    "that is all",
    "that will be all",
    "that'll be all",
    "close parachute",
    "close",
    "dismiss",
    "go away",
];

/// True when the whole utterance says goodbye: "That's all, thanks", "Close Parachute".
pub fn is_goodbye(text: &str) -> bool {
    let n = norm(&clean_transcript(text));
    let words: Vec<&str> = n
        .split(' ')
        .filter(|w| {
            ![
                "thanks", "thank", "you", "hey", "ok", "okay", "please", "for", "now",
            ]
            .contains(w)
        })
        .collect();
    let s = words.join(" ");
    GOODBYES.contains(&s.as_str()) || words.len() > 1 && GOODBYES.contains(&strip_polite(&s))
}

/// True when `text`, said while Parachute works, asks it to stop.
///
/// Looser than [`is_stop`], because there is no request it could be instead, and a stop that is
/// not obeyed is worse than one too many: a short utterance that begins or ends with a stop word
/// counts ("wait, stop", "stop, that is the wrong one"). With `may_go_on` the user may still be
/// adding to the request ("... and stop the timer"), so only words that say nothing else may
/// stand around the stop.
pub fn stops_work(text: &str, may_go_on: bool) -> bool {
    if is_stop(text) {
        return true;
    }
    let n = norm(&clean_transcript(text));
    let words: Vec<&str> = n.split(' ').collect();
    if words.len() > STOP_WORDS_MAX || words.iter().any(|w| NOT_A_STOP.contains(w)) {
        return false;
    }
    let is_stop_word =
        |w: &str| STOP_WORDS.iter().any(|x| norm(x) == w) && !WEAK_STOPS.iter().any(|x| norm(x) == w);
    let only_a_stop = words.iter().any(|w| is_stop_word(w))
        && words
            .iter()
            .all(|w| is_stop_word(w) || AROUND_STOP.iter().any(|x| norm(x) == *w));
    let at_an_end = [words.first(), words.last()]
        .into_iter()
        .flatten()
        .any(|w| is_stop_word(w));
    only_a_stop || (!may_go_on && at_an_end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_is_not_speech() {
        assert!(!heard_speech(&[0; 16000], 16000));
        assert!(!heard_speech(&[20; 16000], 16000)); // about -64 dBFS
        let mut pcm = vec![0i16; 16000];
        pcm[8000..8480].fill(3000);
        assert!(heard_speech(&pcm, 16000));
    }

    #[test]
    fn noise_tags_are_dropped() {
        assert_eq!(clean_transcript("[BLANK_AUDIO]"), "");
        assert_eq!(clean_transcript(" (coughs) ♪ ♪ "), "");
        assert_eq!(clean_transcript("*laughs* open  files [music]"), "open files");
        assert_eq!(clean_transcript("open (the) files"), "open files");
        assert_eq!(clean_transcript("open files (unclosed"), "open files (unclosed");
        assert_eq!(clean_transcript("  Open the Files app. "), "Open the Files app.");
        for said in [
            "Call (415) 555-0123.",
            "calculate 2 * 3 * 4",
            "multiply n * m * k",
            "type print(x) here",
        ] {
            assert_eq!(clean_transcript(said), said);
        }
    }

    #[test]
    fn stop_words_are_whole_utterances() {
        for s in [
            "Stop.",
            "stop stop",
            "Okay, cancel that!",
            "Never mind",
            "Arrête !",
            "Arre\u{302}te !",
            "停止。",
            "Stop, please",
            "hey parachute stop",
        ] {
            assert!(is_stop(s), "{s}");
        }
        for s in [
            "stop the timer",
            "cancel my meeting",
            "open the files app",
            "",
            "[BLANK_AUDIO]",
        ] {
            assert!(!is_stop(s), "{s}");
        }
    }

    #[test]
    fn goodbyes_are_whole_utterances() {
        for s in [
            "Bye.",
            "That's all, thank you.",
            "Okay, that's all for now",
            "Close Parachute",
            "Goodbye Parachute!",
        ] {
            assert!(is_goodbye(s), "{s}");
        }
        for s in [
            "close the window",
            "say goodbye to Anna",
            "thank you",
            "Parachute",
            "",
        ] {
            assert!(!is_goodbye(s), "{s}");
        }
    }

    #[test]
    fn natural_stop_phrases_stop_the_work() {
        for s in [
            "Wait stop",
            "Wait, stop.",
            "No, stop.",
            "Stop right now.",
            "Stop the task.",
            "Stop working.",
            "Stop, please stop.",
            "Oh no, please stop it now!",
            "Dừng lại.",
            "Dừng lại đi",
            "Non, arrête !",
        ] {
            assert!(stops_work(s, false), "{s}");
            assert!(stops_work(s, true), "{s}");
        }
        // Not sure what it is about, but it begins or ends with a stop: better to stop.
        for s in ["Stop, that is the wrong one", "that's the wrong file, stop"] {
            assert!(stops_work(s, false), "{s}");
        }
        for s in [
            "don't stop",
            "Don’t stop.",
            "do not stop",
            "never stop",
            "open the files app",
            "and then stop the music in the living room please",
            "I think the next bus stop is on the left",
            "",
        ] {
            assert!(!stops_work(s, false), "{s}");
        }
        // Said right after the request, this is more of it, not a stop.
        for s in ["stop the timer", "and stop the timer", "cancel my meeting"] {
            assert!(!stops_work(s, true), "{s}");
        }
        // As a request, "stop the timer" stays a task.
        assert!(!is_stop("Stop the timer."));
        assert!(is_stop("Dừng lại."));
    }
}
