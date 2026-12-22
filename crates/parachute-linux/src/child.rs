//! Programs Parachute starts for the agent (its shell, a terminal, an app) do not get the API
//! keys: Parachute keeps those in its own environment, which a child would inherit.
use std::process::Command;

/// `prog`, to be started without the keys in this process's environment: neither those from the
/// settings files ([`parachute_config::store::command`]) nor those the user exported, because
/// here the model decides what runs and reads what it prints.
pub fn command(prog: &str) -> Command {
    let mut c = parachute_config::store::command(prog);
    for (name, _) in std::env::vars_os() {
        if name.to_str().is_some_and(holds_key) {
            c.env_remove(name);
        }
    }
    c
}

fn holds_key(name: &str) -> bool {
    name.ends_with("_API_KEY") || name.ends_with("_AUTH_TOKEN")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_parachute_reads_counts_as_one() {
        for name in [
            "PARACHUTE_API_KEY",
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_AUTH_TOKEN",
            "OPENAI_API_KEY",
            "SPEECH_API_KEY",
            "ELEVENLABS_API_KEY",
            "TYPESAFE_API_KEY",
        ] {
            assert!(holds_key(name), "{name}");
        }
        for name in ["PATH", "PARACHUTE_API", "PARACHUTE_MODEL", "WAYLAND_DISPLAY"] {
            assert!(!holds_key(name), "{name}");
        }
    }
}
