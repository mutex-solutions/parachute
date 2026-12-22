//! Every setting Parachute has: where it lives in `config.toml`, its type, default, valid
//! values and the environment variable it stands for. This table is the single source of
//! truth: the loader, `parachute config`, the Settings window and the docs are built from it.

/// What a value may be.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    /// Free text.
    Text,
    /// `true` or `false`.
    Bool,
    /// A whole number within `min..=max`.
    Int { min: i64, max: i64 },
    /// A number within `min..=max`.
    Float { min: f64, max: f64 },
    /// One of a fixed list of words.
    Choice(&'static [&'static str]),
}

impl Kind {
    /// Short name for docs and error messages.
    pub fn name(&self) -> String {
        match self {
            Kind::Text => "string".into(),
            Kind::Bool => "boolean".into(),
            Kind::Int { min, max } => format!("integer {min}..{max}"),
            Kind::Float { min, max } => format!("number {min}..{max}"),
            Kind::Choice(c) => c
                .iter()
                .map(|c| format!("\"{c}\""))
                .collect::<Vec<_>>()
                .join(" | "),
        }
    }
}

/// One setting.
#[derive(Debug, Clone, Copy)]
pub struct Key {
    /// Dotted path: `section.name` in `config.toml`, or `secrets.name` in `secrets.toml`.
    pub path: &'static str,
    pub kind: Kind,
    /// The value used when the key is absent, as text. Empty: not set.
    pub default: &'static str,
    /// The environment variable that carries this setting (and overrides the file).
    pub env: Option<&'static str>,
    /// Short label for the Settings window.
    pub title: &'static str,
    /// One or two sentences: what it does.
    pub help: &'static str,
    /// An example value, as text.
    pub example: &'static str,
}

impl Key {
    /// `model` of `model.name`.
    pub fn section(&self) -> &'static str {
        self.path.split_once('.').map_or("", |(s, _)| s)
    }
    /// `name` of `model.name`.
    pub fn name(&self) -> &'static str {
        self.path.split_once('.').map_or(self.path, |(_, n)| n)
    }
    /// Secrets live in `secrets.toml` and are never printed in full.
    pub fn is_secret(&self) -> bool {
        self.section() == "secrets"
    }
    /// Settings that hold the address of a server.
    pub fn is_url(&self) -> bool {
        self.name().ends_with("base_url")
    }
    /// `value` as it may be printed: a secret masked, an address without its password.
    pub fn shown(&self, value: &str) -> String {
        if self.is_secret() {
            crate::store::mask(value)
        } else if self.is_url() {
            public_url(value)
        } else {
            value.to_string()
        }
    }
    /// Check `value` (as text) against the kind. Returns the reason when it does not fit.
    pub fn check(&self, value: &str) -> Result<(), String> {
        let v = value.trim();
        // These two never repeat the value: it is, or holds, a secret.
        if v.contains('\0') {
            return Err(format!("{} has a NUL character in it", self.path));
        }
        if v.contains(char::is_control) {
            return Err(format!(
                "{} must be one line, without control characters",
                self.path
            ));
        }
        if self.is_url() && public_url(v) != v {
            return Err(format!(
                "{} must not hold a user name, a password or a `?query`: keys belong in secrets.toml",
                self.path
            ));
        }
        match self.kind {
            Kind::Text => Ok(()),
            Kind::Bool => match v {
                "true" | "false" => Ok(()),
                _ => Err(format!("{} must be true or false (got {v:?})", self.path)),
            },
            Kind::Int { min, max } => match v.parse::<i64>() {
                Ok(n) if (min..=max).contains(&n) => Ok(()),
                _ => Err(format!(
                    "{} must be a whole number from {min} to {max} (got {v:?})",
                    self.path
                )),
            },
            Kind::Float { min, max } => match v.parse::<f64>() {
                Ok(n) if n >= min && n <= max => Ok(()),
                _ => Err(format!(
                    "{} must be a number from {min} to {max} (got {v:?})",
                    self.path
                )),
            },
            Kind::Choice(c) => {
                if c.contains(&v) {
                    Ok(())
                } else {
                    Err(format!(
                        "{} must be one of {} (got {v:?})",
                        self.path,
                        c.join(", ")
                    ))
                }
            }
        }
    }
    /// The environment value for a file value, or `None` when the variable stays unset
    /// (empty text, `auto`, or a flag that is off).
    pub fn env_value(&self, value: &str) -> Option<String> {
        let v = value.trim();
        if v.is_empty() {
            return None;
        }
        match self.kind {
            Kind::Bool if FLAG_ONLY.contains(&self.path) => (v == "true").then(|| "1".to_string()),
            Kind::Bool => Some(if v == "true" { "1" } else { "0" }.to_string()),
            Kind::Choice(_) if v == "auto" => None,
            _ => Some(v.to_string()),
        }
    }
}

/// `url` without what may be a credential: the user name and password before the host, and the
/// query. The rest stays, so the reader still sees which server it is.
pub fn public_url(url: &str) -> String {
    let (scheme, rest) = url
        .split_once("://")
        .map_or(("", url), |(s, r)| (&url[..s.len() + 3], r));
    // The last `@`, because a password can hold a `/` or a `?` that was not encoded.
    let (user, rest) = match rest.rsplit_once('@') {
        Some((_, r)) => ("••••@", r),
        None => ("", rest),
    };
    let (rest, query) = match rest.find(['?', '#']) {
        Some(i) => (&rest[..=i], "••••"),
        None => (rest, ""),
    };
    format!("{scheme}{user}{rest}{query}")
}

/// Booleans whose variable means "on" just by being set, so `false` must leave it unset.
const FLAG_ONLY: &[&str] = &["advanced.debug", "advanced.hypr_exec"];

/// A group of settings: a `[table]` in the file and a page in the Settings window.
#[derive(Debug, Clone, Copy)]
pub struct Section {
    pub id: &'static str,
    pub title: &'static str,
    pub help: &'static str,
}

pub const SECTIONS: &[Section] = &[
    Section {
        id: "model",
        title: "Model",
        help: "The model that plans the work, and where it is served.",
    },
    Section {
        id: "checker",
        title: "Checker",
        help: "How Parachute checks that a task is really done.",
    },
    Section {
        id: "assistant",
        title: "Assistant",
        help: "How the assistant behaves while it works.",
    },
    Section {
        id: "voice",
        title: "Voice",
        help: "Speech to text, text to speech and the microphone.",
    },
    Section {
        id: "turn",
        title: "Turn detection",
        help: "How Parachute decides you have finished speaking. Pick a preset; raw values override it.",
    },
    Section {
        id: "look",
        title: "Look",
        help: "Colours and motion of the pill, the screen glow and this window.",
    },
    Section {
        id: "keys",
        title: "Key bindings",
        help: "The keys `parachute setup bindings` writes for Hyprland.",
    },
    Section {
        id: "advanced",
        title: "Advanced",
        help: "Limits for reading the screen, and debugging.",
    },
    Section {
        id: "secrets",
        title: "Keys and tokens",
        help: "API keys. Stored in secrets.toml (mode 0600), never in config.toml.",
    },
];

const fn k(
    path: &'static str,
    kind: Kind,
    default: &'static str,
    env: Option<&'static str>,
    title: &'static str,
    help: &'static str,
    example: &'static str,
) -> Key {
    Key {
        path,
        kind,
        default,
        env,
        title,
        help,
        example,
    }
}

/// The bounds of `parachute_voice::turn`.
const MS: Kind = Kind::Int {
    min: 100,
    max: 10_000,
};

/// All settings, in the order they appear in the file, the docs and the Settings window.
pub const KEYS: &[Key] = &[
    // --- model
    k(
        "model.provider",
        Kind::Choice(&["auto", "openai", "anthropic"]),
        "auto",
        Some("PARACHUTE_API"),
        "API style",
        "Which API the endpoint speaks. `openai` covers every OpenAI-compatible server (OpenRouter, Ollama, llama.cpp, vLLM, LiteLLM). `auto` goes by the endpoint and the key, and asks you to choose when they do not say whose key it is.",
        "openai",
    ),
    k(
        "model.base_url",
        Kind::Text,
        "",
        Some("PARACHUTE_BASE_URL"),
        "Endpoint",
        "Address of the model server. Empty: https://api.anthropic.com or https://api.openai.com/v1, by API style.",
        "http://localhost:11434/v1",
    ),
    k(
        "model.name",
        Kind::Text,
        "",
        Some("PARACHUTE_MODEL"),
        "Model",
        "Model id as the endpoint knows it. Empty: the provider default.",
        "gpt-6.1-terra",
    ),
    k(
        "model.max_turns",
        Kind::Int { min: 1, max: 100 },
        "12",
        Some("PARACHUTE_MAX_TURNS"),
        "Most turns per task",
        "How many times the model may plan before Parachute gives up on a task.",
        "12",
    ),
    k(
        "model.stream",
        Kind::Bool,
        "true",
        Some("PARACHUTE_STREAM"),
        "Streamed steps",
        "Run each step as soon as the model has written it, instead of waiting for the whole reply.",
        "true",
    ),
    k(
        "model.prewarm",
        Kind::Bool,
        "true",
        Some("PARACHUTE_PREWARM"),
        "Open connections early",
        "Connect to the model and the checker before the first call, to save a handshake.",
        "true",
    ),
    k(
        "model.target_maps",
        Kind::Bool,
        "true",
        Some("PARACHUTE_TARGET_MAPS"),
        "App maps",
        "Show the model Parachute's hints for the apps a task names.",
        "true",
    ),
    k(
        "model.plan_model",
        Kind::Text,
        "",
        Some("PARACHUTE_PLAN_MODEL"),
        "Plan model",
        "A (faster) model for the sentence of the plan check. Empty: the planning model.",
        "deepseek-v41-flash",
    ),
    // --- checker
    k(
        "checker.model",
        Kind::Text,
        "",
        Some("PARACHUTE_CHECK_MODEL"),
        "Check model",
        "The model that checks a task is done. Empty: a fast model on the same endpoint. `planner`: the planning model itself.",
        "gpt-6.3-astra",
    ),
    k(
        "checker.early_check",
        Kind::Bool,
        "true",
        Some("PARACHUTE_EARLY_CHECK"),
        "Check early",
        "Check for done as soon as the screen could show it, without waiting for the planner to say so.",
        "true",
    ),
    k(
        "checker.jev",
        Kind::Bool,
        "true",
        Some("PARACHUTE_JEV"),
        "Use TypeSafe Jev",
        "Ask TypeSafe Jev first when `secrets.typesafe_api_key` is set. Off: Jev is never asked, wherever its key is set; only the check model decides.",
        "true",
    ),
    k(
        "checker.jev_model",
        Kind::Text,
        "jev-latest",
        Some("PARACHUTE_JEV_MODEL"),
        "Jev model",
        "The Jev model id.",
        "jev-latest",
    ),
    // --- assistant
    k(
        "assistant.plan_check",
        Kind::Bool,
        "false",
        Some("PARACHUTE_PLAN_CHECK"),
        "Show the plan first",
        "Say and show what Parachute is about to do and wait for your yes before it acts.",
        "true",
    ),
    // --- voice
    k(
        "voice.stt",
        Kind::Choice(&["auto", "local", "elevenlabs", "command"]),
        "auto",
        Some("PARACHUTE_STT"),
        "Speech to text",
        "`local`: an OpenAI-compatible speech server at `voice.speech_base_url`. `command`: a dictation tool on this computer (`voice.stt_command`). `auto`: local when that URL is set, else ElevenLabs when its key is set, else the dictation tool.",
        "local",
    ),
    k(
        "voice.stt_command",
        Kind::Text,
        "",
        Some("PARACHUTE_STT_COMMAND"),
        "Dictation command",
        "A dictation tool by name (`superwhisper`, `voxtype`, `hex`), or a command that takes a WAV file (`{file}`) and prints the words. Empty: the tool Omarchy uses.",
        "voxtype",
    ),
    k(
        "voice.stt_model",
        Kind::Text,
        "",
        Some("PARACHUTE_STT_MODEL"),
        "STT model",
        "Empty: `whisper-1` (local) or `scribe_v2` (ElevenLabs).",
        "istupakov/parakeet-tdt-0.6b-v3-onnx",
    ),
    k(
        "voice.stt_language",
        Kind::Text,
        "",
        Some("PARACHUTE_STT_LANGUAGE"),
        "Language",
        "Language code of your speech. Empty: detect.",
        "en",
    ),
    k(
        "voice.stt_early",
        Kind::Choice(&["auto", "on", "off"]),
        "auto",
        Some("PARACHUTE_STT_EARLY"),
        "Early transcription",
        "Start transcribing in the pause at the end of a request. `auto`: only for a speech server on this computer or LAN.",
        "auto",
    ),
    k(
        "voice.tts",
        Kind::Choice(&["auto", "local", "elevenlabs", "command", "off"]),
        "auto",
        Some("PARACHUTE_TTS"),
        "Text to speech",
        "Who speaks the answers. `command`: a program on this computer (`voice.tts_command`). `off`: silent. `auto`: like speech to text.",
        "off",
    ),
    k(
        "voice.tts_command",
        Kind::Text,
        "",
        Some("PARACHUTE_TTS_COMMAND"),
        "Speaking command",
        "`spd-say`, or a command that gets the text on stdin and writes WAV or raw PCM to stdout. Empty: a voice found on this computer.",
        "espeak-ng --stdin --stdout",
    ),
    k(
        "voice.tts_model",
        Kind::Text,
        "",
        Some("PARACHUTE_TTS_MODEL"),
        "TTS model",
        "Empty: `tts-1` (local) or `eleven_flash_v2_5` (ElevenLabs).",
        "speaches-ai/Kokoro-82M-v1.0-ONNX",
    ),
    k(
        "voice.tts_voice",
        Kind::Text,
        "",
        Some("PARACHUTE_TTS_VOICE"),
        "Voice",
        "Empty: `alloy` (local) or a premade ElevenLabs voice.",
        "af_heart",
    ),
    k(
        "voice.tts_rate",
        Kind::Int {
            min: 8000,
            max: 96_000,
        },
        "24000",
        Some("PARACHUTE_TTS_RATE"),
        "TTS sample rate",
        "Sample rate of raw PCM from the local server or the speaking command, in Hz.",
        "24000",
    ),
    k(
        "voice.speech_base_url",
        Kind::Text,
        "",
        Some("SPEECH_BASE_URL"),
        "Speech server",
        "Base URL of the local OpenAI-compatible speech server (speaches, for example).",
        "http://localhost:8000/v1",
    ),
    k(
        "voice.mic",
        Kind::Text,
        "",
        Some("PARACHUTE_MIC"),
        "Microphone",
        "A microphone name or part of one (see `parachute listen --list-mics`). Empty: the default input.",
        "MV7",
    ),
    // --- turn
    k(
        "turn.preset",
        Kind::Choice(&["patient", "normal", "fast"]),
        "normal",
        Some("PARACHUTE_TURN"),
        "Preset",
        "`patient` waits longer before it decides you are done, `fast` answers sooner.",
        "patient",
    ),
    k(
        "turn.smart",
        Kind::Choice(&["auto", "text", "model", "off"]),
        "auto",
        Some("PARACHUTE_TURN_SMART"),
        "Smart endpointing",
        "Judge from the words whether a request sounds finished: by rules (`text`), with a model (`model`), both when available (`auto`), or silence only (`off`).",
        "auto",
    ),
    k(
        "turn.silence_ms",
        MS,
        "",
        Some("PARACHUTE_TURN_SILENCE_MS"),
        "Silence",
        "Silence that ends a turn when nothing else is known, in ms. Empty: from the preset.",
        "700",
    ),
    k(
        "turn.min_silence_ms",
        MS,
        "",
        Some("PARACHUTE_TURN_MIN_SILENCE_MS"),
        "Silence when finished",
        "Silence that ends a turn when the request sounds finished, in ms. Empty: from the preset.",
        "300",
    ),
    k(
        "turn.max_silence_ms",
        Kind::Int {
            min: 100,
            max: 20_000,
        },
        "",
        Some("PARACHUTE_TURN_MAX_SILENCE_MS"),
        "Silence when unfinished",
        "Silence that ends a turn when the request sounds unfinished, in ms. Empty: from the preset.",
        "1500",
    ),
    k(
        "turn.merge_ms",
        Kind::Int { min: 0, max: 30_000 },
        "2500",
        Some("PARACHUTE_TURN_MERGE_MS"),
        "Join a late continuation",
        "If it started too early and you go on talking within this long, in ms, both parts are joined into one request. 0: never join.",
        "4000",
    ),
    k(
        "turn.barge_in",
        Kind::Bool,
        "true",
        Some("PARACHUTE_BARGE_IN"),
        "Talk over it",
        "Start talking while it speaks and it stops speaking and listens. Off: it ignores what it hears while it speaks.",
        "false",
    ),
    k(
        "turn.sensitivity_db",
        Kind::Float {
            min: -70.0,
            max: -10.0,
        },
        "-45",
        Some("PARACHUTE_TURN_SENSITIVITY_DB"),
        "Sensitivity",
        "The quietest level that counts as voice, in dBFS. Lower hears softer speech.",
        "-50",
    ),
    k(
        "turn.margin_db",
        Kind::Float { min: 3.0, max: 40.0 },
        "12",
        Some("PARACHUTE_TURN_MARGIN_DB"),
        "Margin over noise",
        "How far above the room's noise voice must be, in dB.",
        "12",
    ),
    k(
        "turn.max_s",
        Kind::Float { min: 2.0, max: 300.0 },
        "30",
        Some("PARACHUTE_TURN_MAX_S"),
        "Longest request",
        "The longest single request, in seconds.",
        "30",
    ),
    k(
        "turn.pre_roll_ms",
        Kind::Int { min: 0, max: 2000 },
        "400",
        Some("PARACHUTE_TURN_PRE_ROLL_MS"),
        "Pre-roll",
        "Audio kept from before your first word, in ms.",
        "400",
    ),
    // --- look
    k(
        "look.follow_theme",
        Kind::Bool,
        "true",
        Some("PARACHUTE_FOLLOW_THEME"),
        "Follow the Omarchy theme",
        "Take colours and font from the current Omarchy theme and follow theme switches live. Off: Parachute's own colours.",
        "true",
    ),
    k(
        "look.reduce_motion",
        Kind::Choice(&["auto", "on", "off"]),
        "auto",
        Some("PARACHUTE_REDUCE_MOTION"),
        "Reduce motion",
        "`on`: still gradients and no screen glow animation. `auto`: follow the desktop's setting.",
        "on",
    ),
    k(
        "look.shape",
        Kind::Choice(&["pill", "theme"]),
        "pill",
        Some("PARACHUTE_SHAPE"),
        "Shape",
        "`pill`: fully round ends. `theme`: the corner rounding of your Hyprland windows.",
        "theme",
    ),
    // --- keys
    k(
        "keys.toggle",
        Kind::Text,
        "SUPER + ALT + P",
        None,
        "Open / close the assistant",
        "The key that opens Parachute; it stays on top until you press it again. Hyprland syntax. Empty: no key.",
        "SUPER + ALT + P",
    ),
    k(
        "keys.hold",
        Kind::Text,
        "",
        None,
        "Hold to talk",
        "Optional key to hold while you speak; letting go runs the request. Empty: no key.",
        "SUPER + SHIFT + ALT + P",
    ),
    k(
        "keys.stop",
        Kind::Text,
        "SUPER + ALT + ESCAPE",
        None,
        "Stop",
        "The key that stops Parachute's work from anywhere. (While it works, Esc alone stops it too.) Empty: no key.",
        "SUPER + ALT + ESCAPE",
    ),
    // --- advanced
    k(
        "advanced.max_nodes",
        Kind::Int { min: 50, max: 5000 },
        "",
        Some("PARACHUTE_MAX_NODES"),
        "Most screen nodes",
        "The most accessibility nodes read from a window. Empty: the built-in limit.",
        "800",
    ),
    k(
        "advanced.tree_deadline_ms",
        Kind::Int { min: 50, max: 10_000 },
        "",
        Some("PARACHUTE_TREE_DEADLINE_MS"),
        "Screen read deadline",
        "The longest one screen read may take, in ms. Empty: the built-in limit.",
        "600",
    ),
    k(
        "advanced.hypr_exec",
        Kind::Bool,
        "false",
        Some("PARACHUTE_HYPR_EXEC"),
        "Launch through Hyprland",
        "Always start apps with Hyprland's exec dispatcher.",
        "false",
    ),
    k(
        "advanced.debug",
        Kind::Bool,
        "false",
        Some("PARACHUTE_DEBUG"),
        "Debug output",
        "Print how the screen was read.",
        "false",
    ),
    // --- secrets
    k(
        "secrets.api_key",
        Kind::Text,
        "",
        Some("PARACHUTE_API_KEY"),
        "Model API key",
        "The key for the model endpoint.",
        "sk-...",
    ),
    k(
        "secrets.speech_api_key",
        Kind::Text,
        "",
        Some("SPEECH_API_KEY"),
        "Speech server key",
        "The key for the local speech server, when it wants one.",
        "sk-...",
    ),
    k(
        "secrets.elevenlabs_api_key",
        Kind::Text,
        "",
        Some("ELEVENLABS_API_KEY"),
        "ElevenLabs key",
        "For ElevenLabs speech to text and text to speech.",
        "sk_...",
    ),
    k(
        "secrets.typesafe_api_key",
        Kind::Text,
        "",
        Some("TYPESAFE_API_KEY"),
        "TypeSafe Jev key",
        "TypeSafe Jev double-checks that a task is really done before Parachute says so. Optional, recommended.",
        "ts_...",
    ),
];

/// Find a key by its dotted path.
pub fn key(path: &str) -> Option<&'static Key> {
    KEYS.iter().find(|k| k.path == path)
}

/// The keys of one section, in order.
pub fn keys_of(section: &str) -> impl Iterator<Item = &'static Key> {
    let section = section.to_string();
    KEYS.iter().filter(move |k| k.section() == section)
}

/// Turn-detection presets as (min, normal, max) silence in ms, for display next to the raw
/// values. Kept in step with `parachute_voice::turn::Preset::silences`.
pub fn turn_preset_silences(preset: &str) -> (u32, u32, u32) {
    match preset {
        "patient" => (600, 1000, 2500),
        "fast" => (250, 400, 1000),
        _ => (350, 600, 1600),
    }
}

/// The schema as Markdown tables, one per section: used for `docs/configuration.md` and
/// `docs/configure-with-an-agent.md`.
pub fn markdown() -> String {
    let mut out = String::new();
    for s in SECTIONS {
        let file = if s.id == "secrets" {
            "secrets.toml"
        } else {
            "config.toml"
        };
        out.push_str(&format!(
            "### `[{}]` — {} ({file})\n\n{}\n\n",
            s.id, s.title, s.help
        ));
        out.push_str(
            "| Key | Type | Default | Environment | Meaning | Example |\n|---|---|---|---|---|---|\n",
        );
        for k in keys_of(s.id) {
            let default = if k.default.is_empty() {
                "(unset)".to_string()
            } else {
                format!("`{}`", k.default)
            };
            let example = match k.kind {
                Kind::Text | Kind::Choice(_) => format!("`{} = \"{}\"`", k.name(), k.example),
                _ => format!("`{} = {}`", k.name(), k.example),
            };
            out.push_str(&format!(
                "| `{}` | {} | {} | {} | {} | {} |\n",
                k.path,
                k.kind.name().replace('|', "\\|"),
                default,
                k.env.map_or("—".to_string(), |e| format!("`{e}`")),
                k.help.replace('|', "\\|"),
                example
            ));
        }
        out.push('\n');
    }
    out
}

/// The schema as JSON, for tools.
pub fn json() -> serde_json::Value {
    serde_json::Value::Array(
        KEYS.iter()
            .map(|k| {
                serde_json::json!({
                    "key": k.path,
                    "type": k.kind.name(),
                    "default": k.default,
                    "env": k.env,
                    "secret": k.is_secret(),
                    "title": k.title,
                    "help": k.help,
                    "example": k.example,
                })
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_examples_fit_their_kind() {
        for k in KEYS {
            if !k.default.is_empty() {
                k.check(k.default).unwrap();
            }
            k.check(k.example).unwrap();
            assert!(SECTIONS.iter().any(|s| s.id == k.section()), "{}", k.path);
        }
    }

    #[test]
    fn paths_and_env_names_are_unique() {
        for (i, a) in KEYS.iter().enumerate() {
            for b in &KEYS[i + 1..] {
                assert_ne!(a.path, b.path);
                if a.env.is_some() {
                    assert_ne!(a.env, b.env);
                }
            }
        }
    }

    /// The agent guide carries the schema; it must not drift from the code.
    /// Regenerate with `parachute config schema --markdown`.
    #[test]
    fn the_guide_has_the_current_schema() {
        let guide = include_str!("../../../docs/configure-with-an-agent.md");
        assert!(
            guide.contains(&markdown()),
            "docs/configure-with-an-agent.md: the key tables are stale"
        );
    }

    /// The configuration reference carries the schema too.
    /// Regenerate with `scripts/gen-config-docs.sh`.
    #[test]
    fn the_reference_has_the_current_schema() {
        let reference = include_str!("../../../docs/configuration.md");
        assert!(
            reference.contains(&markdown()),
            "docs/configuration.md: the key tables are stale; run scripts/gen-config-docs.sh"
        );
    }

    #[test]
    fn env_values() {
        assert_eq!(
            key("model.stream").unwrap().env_value("false").as_deref(),
            Some("0")
        );
        assert_eq!(key("advanced.debug").unwrap().env_value("false"), None);
        assert_eq!(
            key("advanced.debug").unwrap().env_value("true").as_deref(),
            Some("1")
        );
        assert_eq!(key("voice.stt").unwrap().env_value("auto"), None);
        assert_eq!(
            key("voice.stt").unwrap().env_value("local").as_deref(),
            Some("local")
        );
        assert_eq!(key("model.name").unwrap().env_value(""), None);
    }
}
