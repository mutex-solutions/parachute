//! The model list of an endpoint (`GET /v1/models`): it fills the model picker and proves
//! the address and the key without spending a token. The request is made by `curl`, with
//! the key passed on stdin so it never shows in the process list.

use crate::setup::{Endpoint, FIX_ADDRESS, FIX_KEY, FIX_NETWORK, Provider, parse_models};
use std::io::Write;
use std::process::{Command, Stdio};

/// What to ask.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probe {
    pub url: String,
    /// Header lines, e.g. `Authorization: Bearer sk-...`.
    pub headers: Vec<String>,
}

/// The request for an endpoint. An address may end in `/v1` or not.
pub fn plan(e: &Endpoint) -> Probe {
    let base = if e.address.is_empty() {
        e.provider.address()
    } else {
        &e.address
    };
    let base = base.trim_end_matches('/').trim_end_matches("/v1");
    let mut headers = Vec::new();
    if e.provider == Provider::Anthropic {
        headers.push(format!("x-api-key: {}", e.key));
        headers.push("anthropic-version: 2023-06-01".into());
    } else if !e.key.is_empty() {
        headers.push(format!("Authorization: Bearer {}", e.key));
    }
    Probe {
        url: format!("{base}/v1/models"),
        headers,
    }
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

    fn at(provider: Provider, address: &str, key: &str) -> Probe {
        plan(&Endpoint {
            provider,
            address: address.into(),
            key: key.into(),
        })
    }

    #[test]
    fn plans() {
        let p = at(Provider::OpenAi, "", "sk-1");
        assert_eq!(p.url, "https://api.openai.com/v1/models");
        assert_eq!(p.headers, ["Authorization: Bearer sk-1"]);
        let p = at(Provider::Other, "http://localhost:11434/v1/", "");
        assert_eq!(p.url, "http://localhost:11434/v1/models");
        assert!(p.headers.is_empty());
        let p = at(Provider::Anthropic, "https://gw.example", "k");
        assert_eq!(p.url, "https://gw.example/v1/models");
        assert_eq!(p.headers[0], "x-api-key: k");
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
