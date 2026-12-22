//! "Test connection": ask the model endpoint for its model list. That proves the URL, the
//! key and the model id without spending a token. The request is made by `curl`, with the
//! key passed on stdin so it never shows in the process list.

use parachute_config::Config;
use std::io::Write;
use std::process::{Command, Stdio};

/// What to ask.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probe {
    pub url: String,
    /// Header lines, e.g. `Authorization: Bearer sk-...`.
    pub headers: Vec<String>,
    /// The configured model id (may be empty).
    pub model: String,
}

/// Build the probe from the values Parachute would really use (environment included).
pub fn plan(cfg: &Config) -> Probe {
    let eff = |k: &str| cfg.effective(k).0.trim().to_string();
    let (provider, base, key, model) = (
        eff("model.provider"),
        eff("model.base_url"),
        eff("secrets.api_key"),
        eff("model.name"),
    );
    plan_from(&provider, &base, &key, &model)
}

/// The same from plain values.
pub fn plan_from(provider: &str, base: &str, key: &str, model: &str) -> Probe {
    let anthropic = provider == "anthropic" || (provider != "openai" && base.contains("anthropic"));
    let base = base.trim_end_matches('/');
    if anthropic {
        let base = if base.is_empty() {
            "https://api.anthropic.com"
        } else {
            base
        };
        let base = base.trim_end_matches("/v1");
        Probe {
            url: format!("{base}/v1/models"),
            headers: vec![
                format!("x-api-key: {key}"),
                "anthropic-version: 2023-06-01".into(),
            ],
            model: model.into(),
        }
    } else {
        let base = if base.is_empty() {
            "https://api.openai.com/v1"
        } else {
            base
        };
        let mut headers = Vec::new();
        if !key.is_empty() {
            headers.push(format!("Authorization: Bearer {key}"));
        }
        Probe {
            url: format!("{base}/models"),
            headers,
            model: model.into(),
        }
    }
}

/// The outcome, in words for the row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub ok: bool,
    pub text: String,
}

/// Run the probe (blocks for up to 8 s; call it off the main thread).
pub fn run(p: &Probe) -> Outcome {
    let mut config = format!("url = \"{}\"\n", p.url.replace('"', ""));
    for h in &p.headers {
        config.push_str(&format!("header = \"{}\"\n", h.replace(['"', '\n'], "")));
    }
    let child = Command::new("curl")
        .args(["-sS", "-m", "8", "-K", "-", "-w", "\n%{http_code} %{time_total}"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => {
            return Outcome {
                ok: false,
                text: format!("cannot run curl: {e}"),
            };
        }
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(config.as_bytes());
    }
    match child.wait_with_output() {
        Ok(out) => read(
            &String::from_utf8_lossy(&out.stdout),
            &String::from_utf8_lossy(&out.stderr),
            &p.model,
        ),
        Err(e) => Outcome {
            ok: false,
            text: format!("curl failed: {e}"),
        },
    }
}

/// Turn curl's output (body, then a line `<status> <seconds>`) into words.
pub fn read(stdout: &str, stderr: &str, model: &str) -> Outcome {
    let (body, tail) = stdout.rsplit_once('\n').unwrap_or(("", stdout));
    let mut parts = tail.split_whitespace();
    let status: u16 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let ms = parts
        .next()
        .and_then(|s| s.parse::<f64>().ok())
        .map_or(0, |s| (s * 1000.0).round() as u64);
    match status {
        0 => {
            let why = stderr.trim().trim_start_matches("curl: ").to_string();
            let why = why.split_once(") ").map_or(why.clone(), |(_, w)| w.to_string());
            Outcome {
                ok: false,
                text: if why.is_empty() {
                    "No answer from the endpoint".into()
                } else {
                    why
                },
            }
        }
        200..=299 => {
            let count = body.matches("\"id\"").count();
            let mut text = format!("Reachable in {ms} ms");
            if count > 0 {
                text.push_str(&format!(" · {count} models"));
                if !model.is_empty() {
                    if body.contains(&format!("\"{model}\"")) {
                        text.push_str(&format!(" · {model} is served"));
                    } else {
                        // Gateways often serve more than they list, so this is a note, not a failure.
                        text.push_str(&format!(" · {model} is not in its list"));
                    }
                }
            }
            Outcome { ok: true, text }
        }
        401 | 403 => Outcome {
            ok: false,
            text: format!("The endpoint refused the key (HTTP {status})"),
        },
        404 => Outcome {
            ok: false,
            text: "No model list at this URL (HTTP 404): check the endpoint".into(),
        },
        _ => Outcome {
            ok: false,
            text: format!("The endpoint answered HTTP {status}"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plans() {
        let p = plan_from("auto", "", "sk-1", "m");
        assert_eq!(p.url, "https://api.openai.com/v1/models");
        assert_eq!(p.headers, ["Authorization: Bearer sk-1"]);
        let p = plan_from("openai", "http://localhost:11434/v1/", "", "");
        assert_eq!(p.url, "http://localhost:11434/v1/models");
        assert!(p.headers.is_empty());
        let p = plan_from("anthropic", "https://gw.example/v1", "k", "");
        assert_eq!(p.url, "https://gw.example/v1/models");
        assert_eq!(p.headers[0], "x-api-key: k");
        assert_eq!(
            plan_from("auto", "https://api.anthropic.com", "k", "").url,
            "https://api.anthropic.com/v1/models"
        );
    }

    #[test]
    fn reads() {
        let body = "{\"data\":[{\"id\":\"a\"},{\"id\":\"b\"}]}\n200 0.1423";
        assert_eq!(
            read(body, "", "b"),
            Outcome {
                ok: true,
                text: "Reachable in 142 ms · 2 models · b is served".into()
            }
        );
        assert_eq!(
            read(body, "", "c").text,
            "Reachable in 142 ms · 2 models · c is not in its list"
        );
        assert!(read("{}\n401 0.05", "", "").text.contains("refused the key"));
        let o = read(
            "\n000 0.000",
            "curl: (7) Failed to connect to localhost port 1",
            "",
        );
        assert_eq!(o.text, "Failed to connect to localhost port 1");
    }
}
