// SPDX-License-Identifier: MIT
// Ported to Rust from freefall 67d3757, src/freefall/audio/utterance.py,
// Copyright (c) 2026 Freefall contributors. Changed: the polite words list
// names Parachute instead of Freefall; NFD folding is limited to Latin accents
// (no Unicode tables in std). See NOTICE at the repository root.

//! What a recording asks for, before anything is planned.
//!
//! - [`heard_speech`]: false for silence, so nothing is transcribed (or sent to a
//!   cloud speech service) for a recording without one loud enough moment.
//! - [`clean_transcript`]: drops the tags speech-to-text writes for noise
//!   (`[BLANK_AUDIO]`, `(coughing)`, `♪`).
//! - [`is_stop`]: true when the whole utterance is a stop word ("stop", "arrête",
//!   "توقف" ...). "stop the timer" stays a task.

use crate::pcm::rms_dbfs;

/// Quieter than this in every 30 ms window: digital or near silence. Far below
/// speech from any microphone (about -40 to -15 dBFS).
pub const SILENCE_DBFS: f32 = -55.0;

/// True when some 30 ms window of `pcm` is louder than [`SILENCE_DBFS`].
pub fn heard_speech(pcm: &[i16], rate: u32) -> bool {
    let step = ((rate as usize) * 30 / 1000).max(1);
    pcm.chunks(step).any(|w| rms_dbfs(w) > SILENCE_DBFS)
}

/// The spoken words only; "" when the transcript holds nothing but noise tags.
pub fn clean_transcript(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut close: Option<char> = None;
    for ch in text.chars() {
        if let Some(c) = close {
            if ch == c {
                close = None;
                out.push(' ');
            }
            continue;
        }
        match ch {
            '[' => close = Some(']'),
            '(' => close = Some(')'),
            '*' => close = Some('*'),
            '♪' | '♫' => out.push(' '),
            _ => out.push(ch),
        }
    }
    if close.is_some() {
        // An unclosed bracket is not a tag: keep the text as it was said.
        out = text.replace(['♪', '♫'], " ");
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
    let s: String = text
        .replace('’', "'")
        .to_lowercase()
        .chars()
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
];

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
    }

    #[test]
    fn stop_words_are_whole_utterances() {
        for s in [
            "Stop.",
            "stop stop",
            "Okay, cancel that!",
            "Never mind",
            "Arrête !",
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
}
