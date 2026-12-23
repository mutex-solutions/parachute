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
//! - [`stops_work`]: the looser test, for "stop" with more around it.
//! - [`halts_work`]: that, and "Wait!" or "No, don't!", for what is said while Parachute works.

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

/// Words that turn a stop around when they stand right before it: "don't stop". After it they
/// say the same as the stop: "stop, don't do that".
const NOT_A_STOP: &[&str] = &[
    "don't", "dont", "not", "never", "without", "can't", "cannot", "won't", "đừng",
];

/// Words that may stand between the two: "don't you ever stop".
const WITHIN_NOT_A_STOP: &[&str] = &["you", "ever", "just", "please", "now", "let", "it", "dare", "to"];

/// Before a stop at the end of a sentence these make it a thing, not an order: "the next stop".
const A_STOP_IS_A_THING: &[&str] = &[
    "the", "a", "an", "next", "last", "first", "bus", "train", "tram", "metro", "truck", "pit", "full",
    "non", "one", "final",
];

/// Said while Parachute works, each of these alone asks it to stop.
const OBJECTIONS: &[&str] = &[
    "wait",
    "hold on",
    "hang on",
    "hold it",
    "don't",
    "dont",
    "do not",
    "no no",
    "not that",
    "not that one",
    "đừng",
    "khoan",
    "khoan đã",
];

/// Words around an objection that do not change it.
const AROUND_OBJECTION: &[&str] = &[
    "no",
    "oh",
    "hey",
    "whoa",
    "please",
    "parachute",
    "wait",
    "a",
    "second",
    "minute",
    "moment",
    "sec",
    "không",
];

/// What a "don't ..." said to somebody at work forbids. (Not "don't worry", "don't forget".)
const FORBIDDEN: &[&str] = &[
    "do",
    "delete",
    "remove",
    "erase",
    "send",
    "post",
    "publish",
    "submit",
    "share",
    "touch",
    "click",
    "press",
    "tap",
    "open",
    "close",
    "run",
    "buy",
    "pay",
    "order",
    "book",
    "call",
    "install",
    "uninstall",
    "write",
    "type",
    "change",
    "move",
    "save",
    "overwrite",
    "replace",
    "continue",
    "go",
    "xóa",
    "xoá",
    "gửi",
    "làm",
    "mở",
    "bấm",
];

/// Stop words that begin or end ordinary sentences too ("para" is also "for"): they count only
/// as a whole utterance.
const WEAK_STOPS: &[&str] = &["para", "pare", "alto", "freeze", "thôi", "قف"];

/// The most words of a sentence that ends with a stop, or that forbids something.
const STOP_WORDS_MAX: usize = 6;

/// The most words of a sentence that begins with a stop.
const STOP_FIRST_WORDS_MAX: usize = 14;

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

/// Whether `list` holds `w`, a text that went through [`norm`].
fn among(list: &[&str], w: &str) -> bool {
    list.iter().any(|x| norm(x) == w)
}

/// The parts of `text` between its punctuation marks, each through [`norm`].
fn clauses(text: &str) -> Vec<String> {
    clean_transcript(text)
        .split([
            '.', ',', '!', '?', ';', ':', '…', '。', '、', '，', '！', '？', '،', '؟', '؛',
        ])
        .map(norm)
        .filter(|c| !c.is_empty())
        .collect()
}

/// A stop word that counts next to other words too.
fn is_stop_word(w: &str) -> bool {
    among(STOP_WORDS, w) && !among(WEAK_STOPS, w)
}

/// Nothing but a stop, and words that do not change it: "please stop what you are doing".
fn only_a_stop(words: &[&str]) -> bool {
    (words.len() <= STOP_WORDS_MAX && is_stop(&words.join(" ")))
        || words.iter().any(|w| is_stop_word(w))
            && words.iter().all(|w| is_stop_word(w) || among(AROUND_STOP, w))
}

/// Whether the stop word `words[at]` is turned around by what stands before it.
fn turned_around(words: &[&str], at: usize) -> bool {
    words[..at]
        .iter()
        .rev()
        .find(|w| !WITHIN_NOT_A_STOP.contains(w))
        .is_some_and(|w| among(NOT_A_STOP, w))
}

/// True when `text` asks to stop, whatever stands around the stop.
///
/// Looser than [`is_stop`], for when there is no request it could be instead, and a stop that is
/// not obeyed is worse than one too many: a sentence that begins or ends with a stop word counts
/// ("wait, stop", "stop, that is the wrong one", "Stop! Don't do that!"). With `may_go_on` the
/// user may still be adding to a request ("... and stop the timer"), so the stop must be a
/// sentence of its own, or the words with it must say nothing else.
pub fn stops_work(text: &str, may_go_on: bool) -> bool {
    if is_stop(text) {
        return true;
    }
    let clauses = clauses(text);
    let parts: Vec<Vec<&str>> = clauses.iter().map(|c| c.split(' ').collect()).collect();
    // While the request may go on, a stop between commas can be a part of it: then only the first
    // words count ("Whoa, stop, ..."), or the last.
    let opens = parts
        .iter()
        .find(|c| !c.iter().all(|w| among(AROUND_OBJECTION, w)));
    if opens.is_some_and(|c| only_a_stop(c))
        || parts.last().is_some_and(|c| only_a_stop(c))
        || !may_go_on && parts.iter().any(|c| only_a_stop(c))
    {
        return true;
    }
    // Speech-to-text often leaves the punctuation out.
    let words: Vec<&str> = parts.concat();
    let (Some(first), Some(last)) = (words.first(), words.last()) else {
        return false;
    };
    // "Stop don't do that", "stop not that one".
    let and_no = is_stop_word(first) && words.get(1).is_some_and(|w| among(NOT_A_STOP, w));
    if and_no || only_a_stop(&words) {
        return true;
    }
    if may_go_on {
        return false;
    }
    let begins = is_stop_word(first) && words.len() <= STOP_FIRST_WORDS_MAX;
    let before = words.len() - 1;
    let ends = is_stop_word(last)
        && words.len() <= STOP_WORDS_MAX
        && !turned_around(&words, before)
        && !words[..before]
            .last()
            .is_some_and(|w| A_STOP_IS_A_THING.contains(w));
    begins || ends
}

/// True when `text`, said while Parachute works, means that it must not go on: a stop
/// ([`stops_work`]), or an objection to what it is doing ("Wait!", "No, no, no!", "Don't delete
/// that!"). An objection is not a stop word: as an answer to a question it is only a no.
pub fn halts_work(text: &str, may_go_on: bool) -> bool {
    if stops_work(text, may_go_on) {
        return true;
    }
    let clauses = clauses(text);
    let said = clauses.join(" ");
    let words: Vec<&str> = said.split(' ').collect();
    let says_more = |w: &&&str| !among(AROUND_OBJECTION, w);
    let objection = (1..=3).any(|n| words.windows(n).any(|w| among(OBJECTIONS, &w.join(" "))));
    let rest: Vec<&str> = words.iter().filter(says_more).copied().collect();
    if objection && (rest.is_empty() || among(OBJECTIONS, &rest.join(" "))) {
        return true;
    }
    // "Oh no, don't delete that". The user may also be adding "and don't send it": not then.
    let forbids = match rest[..] {
        ["don't" | "dont" | "đừng", verb, ..] | ["do", "not", verb, ..] => among(FORBIDDEN, verb),
        _ => false,
    };
    forbids && !may_go_on && words.len() <= STOP_WORDS_MAX + 2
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
        // Things, not orders.
        for s in [
            "Where is the next stop?",
            "The bus stop",
            "I can't stop.",
            "don't you ever stop",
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

    #[test]
    fn a_stop_with_a_reason_is_a_stop() {
        for s in [
            "Stop! Don't do that!",
            "Stop, don't do that.",
            "stop don't do that",
            "Stop, not that one.",
            "stop not that one",
            "Don't do that, stop!",
            "Please stop what you are doing right now.",
            "Whoa, stop, that is the wrong folder.",
            "That is the wrong folder and I still need every file in it. Stop!",
            "Dừng, đừng xóa.",
        ] {
            assert!(stops_work(s, false), "{s}");
            assert!(halts_work(s, false), "{s}");
        }
        // Also when the request may still go on.
        for s in [
            "Stop! Don't do that!",
            "stop don't do that",
            "Stop, not that one.",
        ] {
            assert!(stops_work(s, true), "{s}");
        }
        assert!(stops_work(
            "stop that is the wrong folder and I still need it",
            false
        ));
        for s in ["Don't stop, go on.", "đừng dừng lại"] {
            assert!(!halts_work(s, false), "{s}");
        }
    }

    #[test]
    fn an_objection_stops_the_work_but_is_no_stop_word() {
        for s in [
            "Wait!",
            "Wait, wait.",
            "Wait a second.",
            "Hold on.",
            "Hang on a minute.",
            "No, no, no!",
            "Don't!",
            "No, don't!",
            "No, not that one!",
            "đừng",
            "Khoan đã.",
        ] {
            assert!(halts_work(s, false), "{s}");
            assert!(halts_work(s, true), "{s}");
            assert!(!stops_work(s, false), "{s}");
        }
        for s in [
            "Don't do that!",
            "No, don't delete that.",
            "Do not send it.",
            "Đừng xóa.",
        ] {
            assert!(halts_work(s, false), "{s}");
        }
        assert!(!halts_work("don't send it", true), "more of the request");
        for s in [
            "No.",
            "Yes.",
            "Don't worry about it.",
            "Don't forget the milk.",
            "I don't know.",
            "Wait for the page to load.",
            "Wait until it is done.",
            "I am on hold on the phone.",
            "The weather is nice.",
            "",
        ] {
            assert!(!halts_work(s, false), "{s}");
        }
    }
}
