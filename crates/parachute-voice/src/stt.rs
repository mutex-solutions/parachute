//! Speech-to-text backends behind one trait.
//!
//! - [`OpenAiStt`]: any OpenAI-compatible `/v1/audio/transcriptions` server, such as
//!   the local GPU speech server (`PARACHUTE_STT=local`, `SPEECH_BASE_URL`).
//! - [`ElevenLabsStt`]: ElevenLabs Scribe, batch (`PARACHUTE_STT=elevenlabs`).

use crate::http::{self, Multipart};
use crate::pcm;
use anyhow::{Context, Result, bail};
use std::sync::Arc;
use std::time::Duration;

/// Turns one recording into text.
pub trait Stt: Send + Sync {
    /// Short name for logs and timing lines, e.g. `local` or `elevenlabs`.
    fn name(&self) -> &str;
    /// True when audio sent to this backend stays on this computer or LAN.
    /// Speculative early transcription is on by default only for these.
    fn stays_local(&self) -> bool;
    /// Transcribe mono 16-bit PCM at `rate`.
    fn transcribe(&self, pcm: &[i16], rate: u32) -> Result<String>;
}

/// Reads one setting; [`std::env::var`] in production, a map in tests.
pub type Lookup<'a> = &'a dyn Fn(&str) -> Option<String>;

/// Read a setting, treating blank values as unset.
pub(crate) fn get(lookup: Lookup, key: &str) -> Option<String> {
    lookup(key)
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// A backend choice; `auto` is the same as unset.
pub(crate) fn choice(lookup: Lookup, key: &str) -> Option<String> {
    get(lookup, key).map(|c| c.to_lowercase()).filter(|c| c != "auto")
}

/// The process environment as a [`Lookup`].
pub fn env(key: &str) -> Option<String> {
    std::env::var(key).ok()
}

/// An OpenAI-compatible transcription endpoint.
pub struct OpenAiStt {
    pub base_url: String,
    pub api_key: Option<String>,
    pub model: String,
    pub language: Option<String>,
    agent: ureq::Agent,
}

impl OpenAiStt {
    pub fn new(base_url: &str, api_key: Option<String>, model: &str) -> Self {
        Self {
            base_url: base_url.to_string(),
            api_key,
            model: model.to_string(),
            language: None,
            agent: http::agent(Duration::from_secs(60)),
        }
    }
}

impl Stt for OpenAiStt {
    fn name(&self) -> &str {
        "local"
    }

    fn stays_local(&self) -> bool {
        http::stays_local(&self.base_url)
    }

    fn transcribe(&self, samples: &[i16], rate: u32) -> Result<String> {
        let wav = pcm::wav_bytes(samples, rate);
        let mut form = Multipart::new()
            .text("model", &self.model)
            .text("response_format", "json");
        if let Some(lang) = &self.language {
            form = form.text("language", lang);
        }
        let (ct, body) = form.file("file", "audio.wav", "audio/wav", &wav).finish();
        let mut req = self
            .agent
            .post(&http::v1_url(&self.base_url, "audio/transcriptions"))
            .set("Content-Type", &ct);
        if let Some(key) = &self.api_key {
            req = req.set("Authorization", &format!("Bearer {key}"));
        }
        let reply: serde_json::Value = http::answer(req.send_bytes(&body))
            .context("speech-to-text request failed")?
            .into_json()?;
        text_of(&reply)
    }
}

/// ElevenLabs Scribe (batch): `POST /v1/speech-to-text`.
pub struct ElevenLabsStt {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub language: Option<String>,
    agent: ureq::Agent,
}

impl ElevenLabsStt {
    pub const DEFAULT_BASE: &'static str = "https://api.elevenlabs.io";

    pub fn new(api_key: String, model: &str) -> Self {
        Self {
            base_url: Self::DEFAULT_BASE.to_string(),
            api_key,
            model: model.to_string(),
            language: None,
            agent: http::agent(Duration::from_secs(60)),
        }
    }
}

impl Stt for ElevenLabsStt {
    fn name(&self) -> &str {
        "elevenlabs"
    }

    fn stays_local(&self) -> bool {
        http::stays_local(&self.base_url)
    }

    fn transcribe(&self, samples: &[i16], rate: u32) -> Result<String> {
        let wav = pcm::wav_bytes(samples, rate);
        let mut form = Multipart::new()
            .text("model_id", &self.model)
            // Scribe tags laughter, footsteps... by default; a command needs only words.
            .text("tag_audio_events", "false");
        if let Some(lang) = &self.language {
            form = form.text("language_code", lang);
        }
        let (ct, body) = form.file("file", "audio.wav", "audio/wav", &wav).finish();
        let url = http::v1_url(&self.base_url, "speech-to-text");
        let req = self
            .agent
            .post(&url)
            .set("Content-Type", &ct)
            .set("xi-api-key", &self.api_key);
        let reply: serde_json::Value = http::answer(req.send_bytes(&body))
            .context("ElevenLabs speech-to-text request failed")?
            .into_json()?;
        text_of(&reply)
    }
}

fn text_of(reply: &serde_json::Value) -> Result<String> {
    match reply.get("text").and_then(|t| t.as_str()) {
        Some(t) => Ok(t.trim().to_string()),
        None => bail!("the speech server's reply has no text"),
    }
}

/// Build the backend named by `PARACHUTE_STT` (`local` or `elevenlabs`).
///
/// Unset or `auto`: `local` when `SPEECH_BASE_URL` is set, else `elevenlabs` when
/// `ELEVENLABS_API_KEY` is set. Other settings: `PARACHUTE_STT_MODEL` (default
/// `whisper-1` for local, `scribe_v2` for ElevenLabs), `PARACHUTE_STT_LANGUAGE`,
/// `SPEECH_API_KEY`, `ELEVENLABS_BASE_URL`. `command` runs `PARACHUTE_STT_COMMAND` on a
/// WAV file (see [`crate::cmd`]); it is also the choice when only that variable is set.
pub fn from_lookup(lookup: Lookup) -> Result<Arc<dyn Stt>> {
    let choice = match choice(lookup, "PARACHUTE_STT") {
        Some(c) => c,
        None if get(lookup, "SPEECH_BASE_URL").is_some() => "local".into(),
        None if get(lookup, "ELEVENLABS_API_KEY").is_some() => "elevenlabs".into(),
        None if get(lookup, "PARACHUTE_STT_COMMAND").is_some() => "command".into(),
        None => {
            bail!(
                "no speech-to-text configured: pick one in Settings, or set SPEECH_BASE_URL (local server), ELEVENLABS_API_KEY or PARACHUTE_STT_COMMAND"
            )
        }
    };
    let model = get(lookup, "PARACHUTE_STT_MODEL");
    let language = get(lookup, "PARACHUTE_STT_LANGUAGE");
    match choice.as_str() {
        "local" | "openai" => {
            let base = get(lookup, "SPEECH_BASE_URL").context("PARACHUTE_STT=local needs SPEECH_BASE_URL")?;
            let mut s = OpenAiStt::new(
                &base,
                get(lookup, "SPEECH_API_KEY"),
                model.as_deref().unwrap_or("whisper-1"),
            );
            s.language = language;
            Ok(Arc::new(s))
        }
        "elevenlabs" => {
            let key = get(lookup, "ELEVENLABS_API_KEY")
                .context("PARACHUTE_STT=elevenlabs needs ELEVENLABS_API_KEY")?;
            let mut s = ElevenLabsStt::new(key, model.as_deref().unwrap_or("scribe_v2"));
            if let Some(b) = get(lookup, "ELEVENLABS_BASE_URL") {
                s.base_url = b;
            }
            s.language = language;
            Ok(Arc::new(s))
        }
        #[cfg(unix)]
        "command" => {
            let command = get(lookup, "PARACHUTE_STT_COMMAND")
                .context("PARACHUTE_STT=command needs PARACHUTE_STT_COMMAND")?;
            Ok(Arc::new(crate::cmd::CommandStt::new(&command)))
        }
        other => bail!("PARACHUTE_STT must be local, elevenlabs or command (got {other:?})"),
    }
}

/// [`from_lookup`] on the process environment.
pub fn from_env() -> Result<Arc<dyn Stt>> {
    from_lookup(&env)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testserver::{Reply, serve};
    use std::collections::HashMap;

    fn map(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn choice_from_environment() {
        let m = map(&[
            ("SPEECH_BASE_URL", "http://127.0.0.1:9"),
            ("ELEVENLABS_API_KEY", "k"),
        ]);
        let s = from_lookup(&|k| m.get(k).cloned()).unwrap();
        assert_eq!(s.name(), "local");
        assert!(s.stays_local());
        let m = map(&[("ELEVENLABS_API_KEY", "k")]);
        let s = from_lookup(&|k| m.get(k).cloned()).unwrap();
        assert_eq!(s.name(), "elevenlabs");
        assert!(!s.stays_local());
        let m = map(&[("PARACHUTE_STT", "local")]);
        assert!(from_lookup(&|k| m.get(k).cloned()).is_err());
        assert!(from_lookup(&|_| None).is_err());
        let m = map(&[("PARACHUTE_STT_COMMAND", "superwhisper")]);
        assert_eq!(from_lookup(&|k| m.get(k).cloned()).unwrap().name(), "command");
        let m = map(&[("PARACHUTE_STT", "command")]);
        assert!(from_lookup(&|k| m.get(k).cloned()).is_err());
        let m = map(&[("PARACHUTE_STT", "nope"), ("ELEVENLABS_API_KEY", "k")]);
        assert!(from_lookup(&|k| m.get(k).cloned()).is_err());
    }

    #[test]
    fn openai_request_and_reply() {
        let (url, seen) = serve(vec![Reply::json(200, r#"{"text":" open files "}"#)]);
        let s = OpenAiStt::new(&url, Some("secret".into()), "m1");
        assert_eq!(s.transcribe(&[0, 1, 2], 16000).unwrap(), "open files");
        let req = seen.join().unwrap().remove(0);
        assert!(req.head.starts_with("POST /v1/audio/transcriptions "));
        assert!(req.head.to_lowercase().contains("authorization: bearer secret"));
        let body = String::from_utf8_lossy(&req.body);
        assert!(body.contains("name=\"model\"\r\n\r\nm1"));
        assert!(body.contains("RIFF"));
    }

    #[test]
    fn elevenlabs_request_and_errors() {
        let (url, seen) = serve(vec![
            Reply::json(200, r#"{"language_code":"eng","text":"list my home folder"}"#),
            Reply::json(401, r#"{"detail":"bad key"}"#),
        ]);
        let mut s = ElevenLabsStt::new("k".into(), "scribe_v2");
        s.base_url = url;
        assert_eq!(s.transcribe(&[0; 10], 16000).unwrap(), "list my home folder");
        let err = s.transcribe(&[0; 10], 16000).unwrap_err();
        assert!(format!("{err:#}").contains("HTTP 401"), "{err:#}");
        let reqs = seen.join().unwrap();
        assert!(reqs[0].head.starts_with("POST /v1/speech-to-text "));
        assert!(reqs[0].head.to_lowercase().contains("xi-api-key: k"));
        assert!(String::from_utf8_lossy(&reqs[0].body).contains("scribe_v2"));
    }

    #[test]
    fn a_key_echoed_by_the_speech_server_is_not_in_the_error() {
        const KEY: &str = "synthetic-privacy-marker";
        let echo = format!(r#"{{"error":{{"message":"bad key {KEY}"}}}}"#);
        for (status, expected) in [(401, "HTTP 401"), (200, "no text")] {
            let (url, _seen) = serve(vec![Reply::json(status, &echo), Reply::json(status, &echo)]);
            let local = OpenAiStt::new(&url, Some(KEY.into()), "m1");
            let mut eleven = ElevenLabsStt::new(KEY.into(), "scribe_v2");
            eleven.base_url = url;
            for s in [&local as &dyn Stt, &eleven] {
                let err = format!("{:#}", s.transcribe(&[0; 10], 16000).unwrap_err());
                assert!(!err.contains(KEY), "{err}");
                assert!(err.contains(expected), "{err}");
            }
        }
    }

    #[test]
    fn a_failed_speech_request_prints_neither_password_nor_key() {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let url = format!("http://u:synthetic-password@127.0.0.1:{port}/private-path-marker");
        for key in ["k", "synthetic-privacy-marker\nx"] {
            let err = OpenAiStt::new(&url, Some(key.into()), "m1")
                .transcribe(&[0; 10], 16000)
                .unwrap_err();
            let err = format!("{err:#}");
            for secret in ["synthetic-password", "private-path-marker", "privacy-marker"] {
                assert!(!err.contains(secret), "{err}");
            }
        }
    }
}
