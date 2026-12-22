//! "Test connection": ask the model endpoint for its model list. That proves the URL, the
//! key and the model id without spending a token. The request is made by `curl`, with the
//! key passed on stdin so it never shows in the process list.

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
    /// The configured model id (may be empty).
    pub model: String,
}

/// Build the probe from the values a run would use (environment included), with the resolver
/// runs use: the key goes where a run would send it. The error says what is missing.
pub fn plan(cfg: &Config) -> Result<Probe, String> {
    plan_from(|name| cfg.var(name))
}

/// The same from any source of variables.
pub fn plan_from(var: impl Fn(&str) -> Option<String>) -> Result<Probe, String> {
    let model = HttpModel::resolve(&var, None).map_err(|e| e.to_string())?;
    let (url, headers) = model.models_request();
    Ok(Probe {
        url,
        headers: headers.iter().map(|(n, v)| format!("{n}: {v}")).collect(),
        model: var("PARACHUTE_MODEL").unwrap_or_default(),
    })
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

    fn planned(vars: &[(&str, &str)]) -> Result<Probe, String> {
        plan_from(|n| vars.iter().find(|(k, _)| *k == n).map(|(_, v)| v.to_string()))
    }

    #[test]
    fn a_generic_key_goes_to_no_vendor_by_default() {
        let e = planned(&[("PARACHUTE_API_KEY", "made-up")]).unwrap_err();
        assert!(e.contains("model.provider"), "{e}");
    }

    #[test]
    fn plans() {
        let p = planned(&[("PARACHUTE_API", "openai"), ("PARACHUTE_API_KEY", "sk-1")]).unwrap();
        assert_eq!(p.url, "https://api.openai.com/v1/models");
        assert_eq!(p.headers, ["authorization: Bearer sk-1"]);
        let p = planned(&[
            ("PARACHUTE_API", "anthropic"),
            ("PARACHUTE_BASE_URL", "https://gw.example/v1/"),
            ("PARACHUTE_API_KEY", "k"),
        ])
        .unwrap();
        assert_eq!(p.url, "https://gw.example/v1/models");
        assert_eq!(p.headers[0], "x-api-key: k");
        assert!(planned(&[]).unwrap_err().contains("no model key"));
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
