//! Voice for Parachute: press a key, speak, hear the answer.
//!
//! - [`device`]: microphone capture and speaker playback through cpal (feature `device`).
//! - [`vad`], [`early`], [`utterance`]: endpointing, speculative early speech-to-text
//!   and transcript checks, ported from freefall.
//! - [`stt`], [`tts`]: speech backends behind traits (an OpenAI-compatible server,
//!   ElevenLabs, or a program on this computer through [`cmd`]), chosen with
//!   `PARACHUTE_STT` and `PARACHUTE_TTS`.
//! - [`hear`]: one request from audio chunks to a transcript, with timings.
//! - [`speaker`]: a background queue of phrases to speak.
//! - [`control`]: one instance at a time, toggled from a key binding.
//!
//! Nothing here knows about the agent; the `parachute listen` command joins the two.

#[cfg(unix)]
pub mod cmd;
#[cfg(unix)]
pub mod control;
#[cfg(feature = "device")]
pub mod device;
pub mod early;
pub mod echo;
pub mod hear;
mod http;
pub mod pcm;
pub mod resample;
pub mod semantic;
pub mod session;
pub mod speaker;
pub mod stt;
#[cfg(test)]
mod testserver;
pub mod tts;
pub mod turn;
pub mod utterance;
pub mod vad;

/// Shorten an agent's answer to something worth saying aloud: the first sentence
/// or two, at most `max` characters, cut at a word.
pub fn spoken(text: &str, max: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::new();
    for (i, sentence) in text.split_inclusive(['.', '!', '?']).enumerate() {
        if i >= 2 || out.len() + sentence.len() > max {
            break;
        }
        out.push_str(sentence);
    }
    if out.is_empty() {
        out = text.chars().take(max).collect();
        if out.len() < text.len()
            && let Some(cut) = out.rfind(' ')
        {
            out.truncate(cut);
        }
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::spoken;

    #[test]
    fn answers_are_shortened_for_speech() {
        assert_eq!(
            spoken("Done. The folder is open. It has 3 files.", 200),
            "Done. The folder is open."
        );
        assert_eq!(spoken("one two three four", 9), "one two");
        assert_eq!(spoken("  Opened   Downloads  ", 200), "Opened Downloads");
    }
}
