//! The setup screen without GTK: providers and their addresses, the model list and its
//! default, and the speech choices this computer offers. The Android app has the same rules
//! and the same words (`SetupCheck.kt`).

use parachute_config::Config;
use parachute_config::speech::{DICTATION, Places};
use parachute_core::agent::model::{Api, HttpModel, vendor_of};

pub const TITLE: &str = "Set up Parachute";
pub const HELP: &str = "One key is enough. Everything else has a working default.";

pub const MODEL_HELP: &str = "The AI that plans the work.";
pub const VOICE_IN_HELP: &str = "How Parachute hears you.";
pub const VOICE_OUT_HELP: &str = "How Parachute answers aloud.";
pub const CHECKER_HELP: &str =
    "TypeSafe Jev double-checks that a task is really done before Parachute says so. Optional, recommended.";

pub const FIX_KEY: &str = "The key was refused. Check that you pasted the whole key.";
pub const FIX_ADDRESS: &str = "No model list at this address. Check the address.";
pub const FIX_NETWORK: &str = "No answer from this address. Check the address and your connection.";
pub const FIX_SCHEME: &str = "Start the address with https:// (or http:// on your own network).";
pub const OTHER_KEY: &str = "Paste the key for this provider. To use the key above, press Save and test.";
pub const LEAVE_ADDRESS: &str = "Press Enter when the address is complete";
pub const NEED_KEY: &str = "Enter your key to see the models";
pub const NEED_ADDRESS: &str = "Enter the address to see the models";

/// The settings this screen edits; the other pages do not repeat them.
pub const KEYS: &[&str] = &[
    "model.provider",
    "model.base_url",
    "secrets.api_key",
    "model.name",
    "voice.stt",
    "voice.tts",
    "voice.speech_base_url",
    "secrets.speech_api_key",
    "secrets.elevenlabs_api_key",
    "secrets.typesafe_api_key",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    Anthropic,
    OpenAi,
    /// Any OpenAI-compatible server; it has no address of its own.
    Other,
}

impl Provider {
    pub const ALL: [Self; 3] = [Self::Anthropic, Self::OpenAi, Self::Other];

    pub fn label(self) -> &'static str {
        match self {
            Self::Anthropic => "Anthropic",
            Self::OpenAi => "OpenAI",
            Self::Other => "Other (OpenAI-compatible)",
        }
    }

    /// The value of `model.provider`.
    pub fn api(self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic",
            _ => "openai",
        }
    }

    pub fn address(self) -> &'static str {
        match self {
            Self::Anthropic => "https://api.anthropic.com",
            Self::OpenAi => "https://api.openai.com/v1",
            Self::Other => "",
        }
    }

    pub fn address_hint(self) -> &'static str {
        match self {
            Self::Anthropic => "e.g. https://api.anthropic.com",
            Self::OpenAi => "e.g. https://api.openai.com/v1",
            Self::Other => "e.g. http://localhost:11434/v1",
        }
    }

    pub fn model_hint(self) -> &'static str {
        match self {
            Self::Anthropic => "e.g. claude-sonnet-5-6",
            Self::OpenAi => "e.g. gpt-6.1-terra",
            Self::Other => "e.g. qwen3:32b",
        }
    }

    /// The provider the saved settings mean. `openai_only`: the environment has a key for
    /// OpenAI and none for Anthropic, which is how `auto` decides.
    pub fn of(api: &str, address: &str, openai_only: bool) -> Self {
        if api != "openai" && !(api != "anthropic" && openai_only) {
            Self::Anthropic
        } else if address.is_empty() || address.contains("api.openai.com") {
            Self::OpenAi
        } else {
            Self::Other
        }
    }

    /// What is saved for a typed address: nothing for the provider's public one.
    pub fn saved_address(self, typed: &str) -> String {
        let typed = typed.trim().trim_end_matches('/');
        let typed = match self {
            // Parachute adds /v1 to an Anthropic address itself.
            Self::Anthropic => typed.trim_end_matches("/v1"),
            _ => typed,
        };
        if typed == self.address() {
            String::new()
        } else {
            typed.to_string()
        }
    }
}

/// The provider, address and key a run would use, the environment included.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub provider: Provider,
    pub address: String,
    pub key: String,
}

impl Endpoint {
    pub fn of(cfg: &Config) -> Self {
        // As runs do: a vendor's own key counts only for that vendor's address.
        let vendor = |api| HttpModel::vendor_key(api, |n| cfg.var(n)).map_or(String::new(), |(_, key)| key);
        let eff = |k: &str| cfg.effective(k).0.trim().to_string();
        let anthropic = vendor(Api::Anthropic);
        let openai = vendor(Api::OpenAi);
        let (key, address) = (eff("secrets.api_key"), eff("model.base_url"));
        // A server of one's own without a key is spoken to in the OpenAI style.
        let own_server = !address.is_empty() && vendor_of(&address).is_none();
        let openai_only = key.is_empty() && anthropic.is_empty() && (own_server || !openai.is_empty());
        let provider = Provider::of(&eff("model.provider"), &address, openai_only);
        let key = match provider {
            _ if !key.is_empty() => key,
            Provider::Anthropic => anthropic,
            _ => openai,
        };
        Self {
            provider,
            address,
            key,
        }
    }
}

/// Whether an address says how to connect. Without it curl would send the key unencrypted.
/// An empty address means the provider's own.
pub fn has_scheme(address: &str) -> bool {
    address.is_empty() || address.starts_with("https://") || address.starts_with("http://")
}

/// The ids in a `/v1/models` answer, in the server's order.
pub fn parse_models(body: &str) -> Vec<String> {
    serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.get("data")?.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|m| m.get("id")?.as_str().map(str::to_string))
        .filter(|id| !id.is_empty())
        .collect()
}

const NOT_CHAT: &[&str] = &[
    "embed",
    "tts",
    "whisper",
    "audio",
    "image",
    "moderation",
    "realtime",
    "transcribe",
];
const PREFERRED: &[&str] = &[
    "claude-sonnet",
    "claude-opus",
    "claude-haiku",
    "gpt-6.1-terra",
    "gpt-6",
    "gpt-5",
    "gpt-4.1",
    "gpt-4o",
];

/// The models that can plan a task (no speech, image or embedding models).
pub fn chat_models(ids: &[String]) -> Vec<String> {
    ids.iter()
        .filter(|id| !NOT_CHAT.iter().any(|w| id.to_lowercase().contains(w)))
        .cloned()
        .collect()
}

/// The version in `id` after the name of its `family`: `[4, 5]` for `claude-sonnet-4-5-20250929`.
/// Four digits or more are a date.
fn version(id: &str, family: &str) -> Vec<u32> {
    let rest = id.split_once(family).map_or("", |(_, rest)| rest);
    rest.split(['-', '.', '@', ':', '_'])
        .skip_while(|part| part.is_empty())
        .map_while(|part| part.parse().ok().filter(|_| part.len() < 4))
        .collect()
}

/// The model to select from a list: the current one when it is listed, else the newest of
/// the preferred families (the plain name before its variants), else the first that can plan.
/// Empty for an empty list.
pub fn pick_default(current: &str, ids: &[String]) -> String {
    if !current.is_empty() && ids.iter().any(|id| id == current) {
        return current.to_string();
    }
    let chat = chat_models(ids);
    PREFERRED
        .iter()
        .find_map(|w| {
            // The first of equals wins, whatever order the server lists them in.
            chat.iter()
                .filter(|id| id.to_lowercase().contains(w))
                .min_by_key(|id| (std::cmp::Reverse(version(&id.to_lowercase(), w)), id.len()))
        })
        .or(chat.first())
        .cloned()
        .unwrap_or_default()
}

/// One entry of the "Voice in" or "Voice out" picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub label: String,
    /// The value of `voice.stt` / `voice.tts`; empty for "nothing here yet".
    pub backend: &'static str,
    /// The value of the matching `_command` setting, for the `command` backend.
    pub command: String,
}

impl Choice {
    fn new(label: impl Into<String>, backend: &'static str, command: &str) -> Self {
        Self {
            label: label.into(),
            backend,
            command: command.into(),
        }
    }
}

const SERVER: &str = "Your own speech server";

/// The ways to hear, the installed dictation tools first.
pub fn voice_in(places: &Places, cfg: &Config) -> Vec<Choice> {
    let found = places.dictation();
    let mut out: Vec<Choice> = found
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let note = if i == 0 { " (recommended)" } else { "" };
            Choice::new(format!("{}{note}", d.title), "command", d.id)
        })
        .collect();
    if found.is_empty() {
        out.push(Choice::new("No dictation tool found", "", ""));
    }
    out.push(Choice::new("ElevenLabs", "elevenlabs", ""));
    out.push(Choice::new(SERVER, "local", ""));
    with_own_command(out, &cfg.effective("voice.stt_command").0)
}

/// The ways to speak, the voices on this computer first.
pub fn voice_out(places: &Places, cfg: &Config) -> Vec<Choice> {
    let mut out: Vec<Choice> = places
        .voices()
        .into_iter()
        .enumerate()
        .map(|(i, v)| {
            let note = if i == 0 { " (on this computer)" } else { "" };
            Choice::new(format!("{}{note}", v.title), "command", &v.command)
        })
        .collect();
    out.push(Choice::new("ElevenLabs", "elevenlabs", ""));
    out.push(Choice::new(SERVER, "local", ""));
    out.push(Choice::new("Off", "off", ""));
    with_own_command(out, &cfg.effective("voice.tts_command").0)
}

/// Keep a command the user wrote by hand among the choices.
fn with_own_command(mut choices: Vec<Choice>, command: &str) -> Vec<Choice> {
    let command = command.trim();
    if !command.is_empty() && !choices.iter().any(|c| c.command == command) {
        let known = DICTATION.iter().find(|d| d.id == command);
        let label = known.map_or("Your own command".into(), |d| {
            format!("{} (not installed)", d.title)
        });
        choices.push(Choice::new(label, "command", command));
    }
    choices
}

/// Which of `choices` the settings mean, read the way a run reads them. `path` is
/// `voice.stt` or `voice.tts`.
pub fn current(choices: &[Choice], cfg: &Config, path: &str) -> usize {
    let eff = |k: &str| cfg.effective(k).0.trim().to_string();
    let (backend, command) = (eff(path), eff(&format!("{path}_command")));
    let by = |b: &str| choices.iter().position(|c| c.backend == b);
    let index = match backend.as_str() {
        "command" | "auto" | "" if backend != "command" && !eff("voice.speech_base_url").is_empty() => {
            by("local")
        }
        "auto" | "" if !eff("secrets.elevenlabs_api_key").is_empty() => by("elevenlabs"),
        "command" | "auto" | "" => choices
            .iter()
            .position(|c| c.backend == "command" && (command.is_empty() || c.command == command))
            .or_else(|| by(""))
            .or_else(|| by("off")),
        b => by(b),
    };
    index.unwrap_or(0)
}

/// One muted line about the choice, when it needs one.
pub fn note(choice: &Choice) -> &'static str {
    match (choice.backend, choice.command.as_str()) {
        ("", _) => "Omarchy installs one for you: Setup > Defaults > Dictation in the Omarchy menu.",
        (_, "superwhisper") => "Uses Superwhisper's model (cloud or offline) and shows in its history.",
        (_, "voxtype") => "Runs on this computer, with the model chosen in Voxtype.",
        (_, "hex") => "Runs on this computer, with the model chosen in Hex.",
        ("off", _) => "Answers are shown, not spoken.",
        _ => "",
    }
}

/// The lines of `parachute setup check --json`: section id, works or not, sentence.
pub fn parse_check(text: &str) -> Vec<(String, Option<bool>, String)> {
    let json = text.lines().find(|l| l.starts_with('{')).unwrap_or("");
    serde_json::from_str::<serde_json::Value>(json)
        .ok()
        .and_then(|v| v.get("sections")?.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|s| {
            Some((
                s.get("id")?.as_str()?.to_string(),
                s.get("ok").and_then(serde_json::Value::as_bool),
                s.get("text")?.as_str()?.to_string(),
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }

    /// Settings that exist only in this test.
    fn cfg(name: &str, values: &[(&str, &str)]) -> Config {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-setup")
            .join(name);
        let mut c = Config::load_from(parachute_config::Paths::in_dir(dir)).unwrap();
        for (k, v) in values {
            c.set(k, v).unwrap();
        }
        c
    }

    #[test]
    fn providers_and_addresses() {
        use Provider::*;
        assert_eq!(Provider::of("auto", "", false), Anthropic);
        assert_eq!(Provider::of("auto", "", true), OpenAi);
        assert_eq!(Provider::of("openai", "", false), OpenAi);
        assert_eq!(Provider::of("openai", "http://localhost:11434/v1", false), Other);
        assert_eq!(Provider::of("anthropic", "https://gw.example", true), Anthropic);
        assert_eq!(Anthropic.saved_address("https://api.anthropic.com/v1/"), "");
        assert_eq!(OpenAi.saved_address("https://api.openai.com/v1"), "");
        assert_eq!(Other.saved_address(" http://h:1/v1/ "), "http://h:1/v1");
    }

    #[test]
    fn a_server_without_a_key_is_shown_as_other() {
        let c = cfg("own-server", &[("model.base_url", "http://localhost:11434/v1")]);
        let e = Endpoint::of(&c);
        assert_eq!((e.provider, e.key.as_str()), (Provider::Other, ""));
        let c = cfg("vendor", &[("model.base_url", "https://api.anthropic.com")]);
        assert_eq!(Endpoint::of(&c).provider, Provider::Anthropic);
    }

    #[test]
    fn an_address_needs_a_scheme() {
        assert!(has_scheme("") && has_scheme("https://a.b/v1") && has_scheme("http://localhost:1"));
        assert!(!has_scheme("api.openai.com/v1") && !has_scheme("file:///etc/passwd"));
    }

    #[test]
    fn the_default_model_is_sensible() {
        let ids = list(&["tts-1", "gpt-4o", "claude-haiku-5-5", "claude-sonnet-5-6"]);
        assert_eq!(pick_default("", &ids), "claude-sonnet-5-6");
        assert_eq!(pick_default("gpt-4o", &ids), "gpt-4o");
        assert_eq!(pick_default("gone", &ids), "claude-sonnet-5-6");
        assert_eq!(pick_default("", &list(&["whisper-1", "qwen4", "llama"])), "qwen4");
        assert_eq!(pick_default("", &[]), "");
        // Gateways list old models first.
        let ids = [
            "claude-sonnet-4-20250514",
            "claude-sonnet-4-5-20250929",
            "claude-sonnet-5-6-thinking",
            "claude-sonnet-5-6",
            "claude-sonnet-5-5",
        ];
        assert_eq!(pick_default("", &list(&ids)), "claude-sonnet-5-6");
        let ids = ["gpt-5-2025-08-07", "gpt-5.4-mini", "openai/gpt-5.10", "gpt-5.5"];
        assert_eq!(pick_default("", &list(&ids)), "openai/gpt-5.10");
        assert_eq!(
            parse_models(r#"{"data":[{"id":"a"},{"x":1},{"id":"b"}]}"#),
            ["a", "b"]
        );
        assert!(parse_models("<html>").is_empty());
    }

    #[test]
    fn speech_choices_follow_the_settings() {
        let none = Places::default();
        let c = cfg("none", &[]);
        let choices = voice_in(&none, &c);
        assert_eq!(choices[current(&choices, &c, "voice.stt")].backend, "");
        let outs = voice_out(&none, &c);
        assert_eq!(outs[current(&outs, &c, "voice.tts")].backend, "off");

        let c = cfg("eleven", &[("secrets.elevenlabs_api_key", "k")]);
        let choices = voice_in(&none, &c);
        assert_eq!(choices[current(&choices, &c, "voice.stt")].backend, "elevenlabs");
        let c = cfg("server", &[("voice.speech_base_url", "http://h/v1")]);
        assert_eq!(choices[current(&choices, &c, "voice.stt")].backend, "local");
        // The address alone turns the voice on too.
        assert_eq!(outs[current(&outs, &c, "voice.tts")].backend, "local");

        // A tool that was removed since, and a command written by hand, stay visible.
        let c = cfg(
            "gone",
            &[("voice.stt", "command"), ("voice.stt_command", "voxtype")],
        );
        let choices = voice_in(&none, &c);
        let at = &choices[current(&choices, &c, "voice.stt")];
        assert_eq!(at.label, "Voxtype (not installed)");
        let c = cfg(
            "own",
            &[("voice.tts", "command"), ("voice.tts_command", "say-it")],
        );
        let outs = voice_out(&none, &c);
        assert_eq!(outs[current(&outs, &c, "voice.tts")].label, "Your own command");
    }

    #[test]
    fn check_output_is_read() {
        let text = "noise\n{\"sections\":[{\"id\":\"model\",\"ok\":true,\"text\":\"Works\"},{\"id\":\"checker\",\"ok\":null,\"text\":\"Not set\"}]}\n";
        assert_eq!(
            parse_check(text),
            [
                ("model".to_string(), Some(true), "Works".to_string()),
                ("checker".to_string(), None, "Not set".to_string())
            ]
        );
        assert!(parse_check("cannot run it").is_empty());
    }
}
