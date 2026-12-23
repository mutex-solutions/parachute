//! `parachute setup check`: try each part of the setup the way a run would use it — the
//! model, voice in, voice out and the done-checker. The Settings window's "Save and test"
//! runs this and shows the lines; the Android app says the same sentences.
//!
//! Unlike `parachute doctor` it makes real (tiny) calls: one short question to the model,
//! half a second of sound to the speech service, one word to the voice, one question to Jev.

use parachute_core::agent::decider::{Decider, Jev};
use parachute_core::agent::model::{HttpModel, Model, Msg};
use parachute_voice::cmd::Tool;
use serde::Serialize;
use std::time::{Duration, Instant};

/// What one section's test found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Section {
    /// `model`, `voice_in`, `voice_out` or `checker`.
    pub id: &'static str,
    /// `true`: it works. `false`: it does not, and `text` says what to do. `None`: not used.
    pub ok: Option<bool>,
    pub text: String,
}

/// How long the voice may take for one word.
const PATIENCE: Duration = Duration::from_secs(8);

type Found = (Option<bool>, String);
type Test = fn() -> Found;

fn works(what: &str, since: Instant) -> Found {
    (
        Some(true),
        format!("Works · {what} answered in {} ms", since.elapsed().as_millis()),
    )
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

/// Run the four tests side by side.
pub fn sections() -> Vec<Section> {
    let tests: [(&'static str, Test); 4] = [
        ("model", model),
        ("voice_in", voice_in),
        ("voice_out", voice_out),
        ("checker", checker),
    ];
    let running = tests.map(|(id, test)| (id, std::thread::spawn(test)));
    running
        .into_iter()
        .map(|(id, handle)| {
            let (ok, text) = handle
                .join()
                .unwrap_or_else(|_| (Some(false), "The test crashed. Try again.".into()));
            Section { id, ok, text }
        })
        .collect()
}

/// Print the result; the exit code is 1 when a section does not work.
pub fn run(json: bool) -> i32 {
    let found = sections();
    if json {
        println!("{}", serde_json::json!({ "sections": found }));
    } else {
        for s in &found {
            let mark = match s.ok {
                Some(true) => "✓",
                Some(false) => "✗",
                None => "-",
            };
            println!("{mark} {:<13}{}", title(s.id), s.text);
        }
    }
    i32::from(found.iter().any(|s| s.ok == Some(false)))
}

fn title(id: &str) -> &'static str {
    match id {
        "model" => "Model",
        "voice_in" => "Voice in",
        "voice_out" => "Voice out",
        _ => "Done-checker",
    }
}

fn model() -> Found {
    let model = match HttpModel::from_env(None) {
        Ok(m) => m,
        Err(e) if format!("{e:#}").contains("no model key") => {
            return (Some(false), "Paste your key first.".into());
        }
        Err(e) => return (Some(false), format!("{e:#}")),
    };
    let ask = Msg {
        user: true,
        text: "Reply with the single word OK.".into(),
    };
    let start = Instant::now();
    match model.complete("You are a connection test.", &[ask]) {
        Ok(_) => works(&model.model, start),
        Err(e) => {
            let error = format!("{e:#}");
            let refused = ["HTTP 401", "HTTP 403"].iter().any(|s| error.contains(s));
            match HttpModel::withheld_key(|n| std::env::var(n).ok()).filter(|_| refused) {
                Some(name) => (
                    Some(false),
                    format!("This address wants a key. {name} is not sent there: paste the key in Settings."),
                ),
                None => (Some(false), plain(&error, &model.model)),
            }
        }
    }
}

/// A service's error as one plain sentence and what to do about it.
fn plain(error: &str, model: &str) -> String {
    let error = error.trim_start_matches("model call failed: ");
    let e = error.to_lowercase();
    let status = ["http ", "status code "]
        .iter()
        .find_map(|p| e.split(p).nth(1)?.get(..3)?.parse::<u16>().ok())
        .unwrap_or(0);
    let has = |words: &[&str]| words.iter().any(|w| e.contains(w));
    match status {
        401 | 403 => "The key was refused. Check that you pasted the whole key.".into(),
        400 | 404
            if !model.is_empty()
                && has(&["model"])
                && has(&["not_found", "not found", "exist", "unknown"]) =>
        {
            format!("This provider does not know {model}. Pick a model from the list.")
        }
        404 | 405 => "Nothing useful at this address. Check the address.".into(),
        402 | 429 => {
            "The provider said no for now: too many requests, or no credit left. Check your plan.".into()
        }
        500..=599 => "The provider has a problem right now. Try again in a minute.".into(),
        0 if has(&[
            "dns",
            "resolve",
            "connect",
            "network",
            "unreachable",
            "timed out",
            "timeout",
            "refused",
        ]) =>
        {
            "No answer from this address. Check the address and your connection.".into()
        }
        _ => {
            let text: String = error.chars().take(140).collect();
            format!("It did not work: {text}")
        }
    }
}

/// A speech service's error. A speech server has its own key, not the model's.
fn speech_error(error: &str, name: &str) -> String {
    let refused = ["HTTP 401", "HTTP 403"].iter().any(|s| error.contains(s));
    if refused && name == SPEECH_SERVER {
        "The speech server refused the key, or needs one. Check Speech server key.".into()
    } else {
        plain(error, "")
    }
}

const SPEECH_SERVER: &str = "speech server";

/// The name people know a speech backend by.
fn service(backend: &str, command: Option<String>) -> String {
    match backend {
        "elevenlabs" => "ElevenLabs".into(),
        "command" => {
            let command = command.unwrap_or_default();
            parachute_config::speech::DICTATION
                .iter()
                .find(|d| d.id == command.trim())
                .map_or_else(
                    || {
                        command
                            .split_whitespace()
                            .next()
                            .unwrap_or("the command")
                            .to_string()
                    },
                    |d| d.title.to_string(),
                )
        }
        _ => SPEECH_SERVER.into(),
    }
}

fn voice_in() -> Found {
    let command = env("PARACHUTE_STT_COMMAND");
    let stt = match parachute_voice::stt::from_env() {
        Ok(s) => s,
        Err(e) => return (Some(false), not_ready(&format!("{e:#}"), true)),
    };
    let name = service(stt.name(), command.clone());
    let start = Instant::now();
    if stt.name() == "command" && Tool::of(command.as_deref().unwrap_or("")) == Tool::Superwhisper {
        // It keeps a history of everything it hears: ask whether it is ready instead.
        return if superwhisper_ready() {
            (Some(true), "Works · Superwhisper is running".into())
        } else {
            (
                Some(false),
                "Superwhisper is not running. Open Superwhisper once, then test again.".into(),
            )
        };
    }
    // Half a second of a quiet tone: enough to prove the address, the key and the model.
    let tone: Vec<i16> = (0..8000)
        .map(|i| ((i as f32 * 0.05).sin() * 3000.0) as i16)
        .collect();
    match stt.transcribe(&tone, parachute_voice::pcm::RATE) {
        Ok(_) => works(&name, start),
        Err(e) => (Some(false), speech_error(&format!("{e:#}"), &name)),
    }
}

fn superwhisper_ready() -> bool {
    std::process::Command::new("superwhisper")
        .arg("status")
        .output()
        .ok()
        .and_then(|o| serde_json::from_slice::<serde_json::Value>(&o.stdout).ok())
        .is_some_and(|v| v["ready"].as_bool() == Some(true))
}

/// What is missing before a speech backend can be tried.
fn not_ready(error: &str, input: bool) -> String {
    if error.contains("ELEVENLABS_API_KEY") && !error.contains("SPEECH_BASE_URL") {
        "Paste your ElevenLabs key first.".into()
    } else if error.contains("SPEECH_BASE_URL") && !error.contains("ELEVENLABS_API_KEY") {
        "Enter the speech server address first.".into()
    } else if input {
        "No dictation tool on this computer. Install one in Omarchy (Setup > Defaults > Dictation) or pick another option.".into()
    } else {
        error.into()
    }
}

fn voice_out() -> Found {
    let command = env("PARACHUTE_TTS_COMMAND");
    let tts = match parachute_voice::tts::from_env() {
        Ok(Some(t)) => t,
        Ok(None) => return (None, "Off · answers are shown, not spoken".into()),
        Err(e) => return (Some(false), not_ready(&format!("{e:#}"), false)),
    };
    let name = service(tts.name(), command.clone());
    let speaks_itself = command.as_deref().map(str::trim) == Some("spd-say");
    let start = Instant::now();
    let mut heard = 0;
    let done = tts.speak("Ready.", &mut |_, samples| {
        heard += samples.len();
        start.elapsed() < PATIENCE
    });
    if start.elapsed() >= PATIENCE {
        return (
            Some(false),
            format!(
                "{name} did not finish one word in {} s. Check your sound output, or pick another option.",
                PATIENCE.as_secs()
            ),
        );
    }
    match done {
        Ok(()) if heard > 0 || (speaks_itself && tts.name() == "command") => works(&name, start),
        Ok(()) => (
            Some(false),
            format!("{name} made no sound. Check it, or pick another option."),
        ),
        Err(e) => (Some(false), speech_error(&format!("{e:#}"), &name)),
    }
}

fn checker() -> Found {
    let Some(mut jev) = Jev::from_env() else {
        return (None, "Not set · Parachute works without it".into());
    };
    let start = Instant::now();
    match jev.is_done("Say hello", "The screen shows: hello") {
        Ok(_) => works("Jev", start),
        Err(e) => (Some(false), plain(&format!("{e:#}"), "")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_say_what_to_do() {
        let key = plain("model call failed: HTTP 401: {\"error\":\"bad\"}", "m");
        assert_eq!(key, "The key was refused. Check that you pasted the whole key.");
        assert!(
            plain("model call failed: HTTP 404: model: m not_found_error", "m").contains("does not know m")
        );
        assert!(plain("model call failed: HTTP 404: page not found", "m").contains("Check the address"));
        let net = plain(
            "model call failed: http://x/v1: Dns Failed: resolve dns name",
            "m",
        );
        assert!(net.starts_with("No answer from this address"), "{net}");
        assert!(plain("model call failed: HTTP 529: overloaded", "m").contains("Try again"));
        assert!(plain("model call failed: HTTP 429: slow down", "m").contains("Check your plan"));
    }

    #[test]
    fn missing_pieces_are_named() {
        let eleven =
            parachute_voice::stt::from_lookup(&|k| (k == "PARACHUTE_STT").then(|| "elevenlabs".into()));
        let text = |r: anyhow::Result<_>| format!("{:#}", r.map(|_| ()).unwrap_err());
        assert_eq!(not_ready(&text(eleven), true), "Paste your ElevenLabs key first.");
        let local = parachute_voice::stt::from_lookup(&|k| (k == "PARACHUTE_STT").then(|| "local".into()));
        assert_eq!(
            not_ready(&text(local), true),
            "Enter the speech server address first."
        );
        let none = parachute_voice::stt::from_lookup(&|_| None);
        assert!(not_ready(&text(none), true).contains("Setup > Defaults > Dictation"));
    }

    #[test]
    fn services_have_their_own_names() {
        assert_eq!(service("command", Some("superwhisper".into())), "Superwhisper");
        assert_eq!(service("command", Some("espeak-ng --stdin".into())), "espeak-ng");
        assert_eq!(service("local", None), "speech server");
        // Its key is not the model's.
        let refused = "speech-to-text request failed: HTTP 401: no";
        assert!(speech_error(refused, "speech server").contains("Speech server key"));
        assert!(speech_error(refused, "ElevenLabs").starts_with("The key was refused"));
    }
}
