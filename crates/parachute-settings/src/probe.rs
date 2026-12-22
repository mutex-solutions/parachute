//! The model list of an endpoint (`GET /v1/models`): it fills the model picker and proves
//! the address and the key without spending a token. The request is made by `curl`, with
//! the key passed on stdin so it never shows in the process list.

use crate::setup::{FIX_ADDRESS, FIX_KEY, FIX_NETWORK, parse_models};
use parachute_config::Config;
use parachute_core::agent::model::HttpModel;
use std::io::Write;
use std::process::{Command, Stdio};

/// What to ask.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probe {
    pub url: String,
    /// Header lines, e.g. `Authorization: Bearer sk-...`.
    pub headers: Vec<String>,
}

/// The request, planned with the resolver runs use (environment included): the key goes only
/// where a run would send it. The error says what is missing.
pub fn plan(cfg: &Config) -> Result<Probe, String> {
    plan_from(|name| cfg.var(name))
}

/// The same from any source of variables.
pub fn plan_from(var: impl Fn(&str) -> Option<String>) -> Result<Probe, String> {
    let (url, headers) = HttpModel::resolve(var, None)
        .map_err(|e| e.to_string())?
        .models_request();
    Ok(Probe {
        url,
        headers: headers.iter().map(|(n, v)| format!("{n}: {v}")).collect(),
    })
}

/// Fetch the model ids, or say in one sentence what to fix. Blocks for up to 8 s; call it
/// off the main thread.
pub fn run(p: &Probe) -> Result<Vec<String>, String> {
    let clean = |s: &str| s.replace(['"', '\\', '\n', '\r'], "");
    let mut config = format!("url = \"{}\"\n", clean(&p.url));
    for h in &p.headers {
        config.push_str(&format!("header = \"{}\"\n", clean(h)));
    }
    let mut child = Command::new("curl")
        .args([
            "-q",
            "-g",
            "-sS",
            "--proto",
            "=http,https",
            "-m",
            "8",
            "-K",
            "-",
            "-w",
            "\n%{http_code}",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Cannot run curl: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(config.as_bytes());
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("Cannot run curl: {e}"))?;
    read(&String::from_utf8_lossy(&out.stdout))
}

/// Read curl's output: the body, then a line with the status.
pub fn read(stdout: &str) -> Result<Vec<String>, String> {
    let (body, status) = stdout.rsplit_once('\n').unwrap_or(("", stdout));
    match status.trim().parse().unwrap_or(0) {
        200..=299 => Ok(parse_models(body)),
        401 | 403 => Err(FIX_KEY.into()),
        0 => Err(FIX_NETWORK.into()),
        _ => Err(FIX_ADDRESS.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(vars: &[(&str, &str)]) -> Result<Probe, String> {
        plan_from(|n| vars.iter().find(|(k, _)| *k == n).map(|(_, v)| v.to_string()))
    }

    #[test]
    fn plans() {
        let p = at(&[("PARACHUTE_API", "openai"), ("PARACHUTE_API_KEY", "sk-1")]).unwrap();
        assert_eq!(p.url, "https://api.openai.com/v1/models");
        assert_eq!(p.headers, ["authorization: Bearer sk-1"]);
        // Ollama: an address, no key.
        let local = ("PARACHUTE_BASE_URL", "http://localhost:11434/v1/");
        let p = at(&[("PARACHUTE_API", "openai"), local]).unwrap();
        assert_eq!(p.url, "http://localhost:11434/v1/models");
        assert!(p.headers.is_empty());
        // Nobody said whose key this is: it goes nowhere.
        assert!(at(&[("PARACHUTE_API_KEY", "k")]).is_err());
    }

    #[test]
    fn reads() {
        assert_eq!(
            read("{\"data\":[{\"id\":\"a\"}]}\n200"),
            Ok(vec!["a".to_string()])
        );
        assert_eq!(read("{}\n401"), Err(FIX_KEY.to_string()));
        assert_eq!(read("nope\n404"), Err(FIX_ADDRESS.to_string()));
        assert_eq!(read("\n000"), Err(FIX_NETWORK.to_string()));
    }
}
