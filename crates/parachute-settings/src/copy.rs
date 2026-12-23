//! The words of the Settings window: for each setting a title and one short sentence that
//! says what it does, and readable names for the words of a list. The schema's own help
//! (longer, with the key names) is in each row's tooltip and in `docs/reference/configuration.md`.
//! A setting without an entry here shows the schema's title and first sentence.

use parachute_config::schema::Key;

/// `(path, title, hint)`.
const ROWS: &[(&str, &str, &str)] = &[
    (
        "checker.model",
        "Check model",
        "Looks at the screen and decides if the task is done. Empty: a fast model from the same provider.",
    ),
    (
        "checker.early_check",
        "Check early",
        "Finish as soon as the screen shows the result, without another model turn.",
    ),
    (
        "checker.jev",
        "Use TypeSafe Jev",
        "Ask Jev first when a key is set, then the check model.",
    ),
    ("checker.jev_model", "Jev model", "Which version of Jev to ask."),
    (
        "secrets.typesafe_api_key",
        "TypeSafe Jev key",
        "Without it the check model decides alone.",
    ),
    (
        "voice.mic",
        "Match by name",
        "For a microphone that is not in the list: its name, or a part of it.",
    ),
    ("voice.stt", "Service", "What turns your speech into text."),
    (
        "voice.stt_model",
        "Model",
        "Empty: whisper-1 on your server, scribe_v2 at ElevenLabs.",
    ),
    (
        "voice.stt_language",
        "Language",
        "A code such as en or vi. Empty: detected from your speech.",
    ),
    (
        "voice.stt_early",
        "Transcribe early",
        "Transcribe during your last pause, so the answer comes sooner. Automatic: only for a server on your network.",
    ),
    (
        "voice.stt_command",
        "Dictation program",
        "A tool's name (superwhisper, voxtype, hex) or your own command. Empty: the tool Omarchy uses.",
    ),
    (
        "voice.tts_command",
        "Speaking program",
        "Gets the text and gives back sound. Empty: a voice found on this computer.",
    ),
    ("voice.tts", "Service", "What reads the answers aloud."),
    (
        "voice.tts_model",
        "Model",
        "Empty: tts-1 on your server, eleven_flash_v2_5 at ElevenLabs.",
    ),
    (
        "voice.tts_voice",
        "Voice",
        "The voice's name or id. Empty: the service's standard voice.",
    ),
    (
        "voice.tts_rate",
        "Sample rate",
        "Change it only if the voice sounds too fast or too slow.",
    ),
    (
        "voice.speech_base_url",
        "Speech server address",
        "Your own OpenAI-compatible speech server, for example speaches.",
    ),
    (
        "secrets.speech_api_key",
        "Speech server key",
        "Only if your server asks for one.",
    ),
    (
        "secrets.elevenlabs_api_key",
        "ElevenLabs key",
        "For speech to text and text to speech in the cloud.",
    ),
    ("turn.preset", "Pace", ""),
    (
        "turn.smart",
        "Listen to the words",
        "Wait longer when a sentence sounds unfinished, less when it sounds complete.",
    ),
    (
        "turn.barge_in",
        "Interrupt by talking",
        "Parachute stops speaking and listens when you start to talk.",
    ),
    (
        "turn.merge_ms",
        "Join follow-ups",
        "If you go on talking within this time, both parts become one request.",
    ),
    ("turn.silence_ms", "Normal pause", "Silence that ends a request."),
    (
        "turn.min_silence_ms",
        "Pause after a complete sentence",
        "Silence that ends a request that sounds finished.",
    ),
    (
        "turn.max_silence_ms",
        "Pause after an unfinished sentence",
        "Silence that ends a request that sounds cut off.",
    ),
    (
        "turn.sensitivity_db",
        "Quietest voice",
        "Lower hears softer speech, and more background noise.",
    ),
    (
        "turn.margin_db",
        "Above the noise",
        "How much louder than the room your voice must be.",
    ),
    (
        "turn.max_s",
        "Longest request",
        "Recording stops after this time.",
    ),
    (
        "turn.pre_roll_ms",
        "Keep before the first word",
        "Audio kept from just before you speak, so no word is cut.",
    ),
    (
        "look.follow_theme",
        "Follow the Omarchy theme",
        "Use its colours and font, and change with it. Off: Parachute's own colours.",
    ),
    (
        "look.shape",
        "Pill corners",
        "Fully round, or the same as your windows.",
    ),
    (
        "look.reduce_motion",
        "Reduce motion",
        "Still colours and no moving glow. Automatic: the desktop's setting.",
    ),
    (
        "advanced.max_nodes",
        "Screen element limit",
        "How many buttons, texts and fields are read from one window. Empty: the built-in limit.",
    ),
    (
        "advanced.tree_deadline_ms",
        "Screen reading time limit",
        "Give up reading a slow window after this time. Empty: the built-in limit.",
    ),
    (
        "advanced.hypr_exec",
        "Start apps through Hyprland",
        "Always let Hyprland start apps, not the desktop's own launcher.",
    ),
    (
        "advanced.debug",
        "Debug output",
        "Print how the screen was read. For bug reports.",
    ),
];

fn entry(path: &str) -> Option<&'static (&'static str, &'static str, &'static str)> {
    ROWS.iter().find(|r| r.0 == path)
}

/// The row's title.
pub fn title(key: &Key) -> &'static str {
    entry(key.path).map_or(key.title, |r| r.1)
}

/// The sentence under the title.
pub fn hint(key: &Key) -> String {
    if let Some(row) = entry(key.path) {
        return row.2.to_string();
    }
    let plain = key.help.replace('`', "");
    let first = plain.split(". ").next().unwrap_or("").trim_end_matches('.');
    if first.is_empty() {
        String::new()
    } else {
        format!("{first}.")
    }
}

/// The unit shown behind a number field.
pub fn unit(path: &str) -> Option<&'static str> {
    Some(match path {
        "voice.tts_rate" => "Hz",
        "turn.sensitivity_db" | "turn.margin_db" => "dB",
        "turn.max_s" => "s",
        p if p.ends_with("_ms") => "ms",
        _ => return None,
    })
}

/// A word of a list as the window shows it.
pub fn choice(path: &str, word: &str) -> String {
    let known = match (path, word) {
        (_, "auto") => "Automatic",
        ("voice.stt" | "voice.tts", "local") => "Speech server",
        ("voice.stt" | "voice.tts", "command") => "Program on this computer",
        (_, "elevenlabs") => "ElevenLabs",
        ("model.provider", "openai") => "OpenAI",
        ("model.provider", "anthropic") => "Anthropic",
        ("turn.smart", "text") => "By rules",
        ("turn.smart", "model") => "With a model",
        ("turn.smart", "off") => "Silence only",
        ("look.shape", "pill") => "Round",
        ("look.shape", "theme") => "Like windows",
        _ => "",
    };
    if !known.is_empty() {
        return known.to_string();
    }
    let mut c = word.chars();
    c.next()
        .map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use parachute_config::schema::{self, Kind};

    #[test]
    fn every_text_is_a_sentence_and_every_path_exists() {
        for (path, title, hint) in ROWS {
            assert!(schema::key(path).is_some(), "{path} is not a setting");
            assert!(title.starts_with(char::is_uppercase), "{title}");
            assert!(!title.ends_with('.'), "{title}");
            if !hint.is_empty() {
                assert!(
                    hint.starts_with(char::is_uppercase) && hint.ends_with('.'),
                    "{hint}"
                );
            }
            assert!(hint.chars().count() <= 110, "too long: {hint}");
        }
        // A setting this file does not know still reads as a sentence.
        for key in schema::KEYS {
            let hint = hint(key);
            assert!(!hint.contains('`'), "{hint}");
            assert!(hint.is_empty() || hint.starts_with(char::is_uppercase), "{hint}");
        }
    }

    #[test]
    fn list_words_start_with_a_capital() {
        for key in schema::KEYS {
            if let Kind::Choice(words) = key.kind {
                for word in words {
                    let shown = choice(key.path, word);
                    assert!(shown.starts_with(char::is_uppercase), "{shown}");
                }
            }
        }
        assert_eq!(choice("look.reduce_motion", "off"), "Off");
        assert_eq!(unit("turn.merge_ms"), Some("ms"));
        assert_eq!(unit("model.name"), None);
    }
}
