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
//! - [`clock`]: the time both go by; tests move it by hand.
//! - [`control`]: one instance at a time, toggled from a key binding.
//!
//! Nothing here knows about the agent; the `parachute listen` command joins the two.

pub mod clock;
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
