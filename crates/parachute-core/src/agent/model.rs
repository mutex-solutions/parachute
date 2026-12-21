//! Model clients behind one trait: Anthropic Messages and OpenAI-compatible chat.
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct Msg {
    pub user: bool,
    pub text: String,
}

#[derive(Debug, Clone, Default)]
pub struct Reply {
    pub text: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub ms: u64,
}

pub trait Model {
    fn complete(&self, system: &str, messages: &[Msg]) -> Result<Reply>;
    fn name(&self) -> String;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Api {
    Anthropic,
    OpenAi,
}

pub struct HttpModel {
    pub api: Api,
    pub base_url: String,
    pub key: String,
    pub model: String,
    pub max_tokens: u32,
    agent: ureq::Agent,
}

fn env(names: &[&str]) -> Option<String> {
    names
        .iter()
        .find_map(|n| std::env::var(n).ok().filter(|v| !v.trim().is_empty()))
}

impl HttpModel {
    /// Configuration, first match wins:
    /// PARACHUTE_BASE_URL / PARACHUTE_API_KEY / PARACHUTE_MODEL / PARACHUTE_API (anthropic|openai),
    /// then ANTHROPIC_BASE_URL + ANTHROPIC_AUTH_TOKEN or ANTHROPIC_API_KEY,
    /// then OPENAI_BASE_URL + OPENAI_API_KEY.
    pub fn from_env(model_override: Option<&str>) -> Result<Self> {
        let api = match env(&["PARACHUTE_API"]).as_deref() {
            Some("openai") => Some(Api::OpenAi),
            Some("anthropic") => Some(Api::Anthropic),
            Some(other) => bail!("PARACHUTE_API must be anthropic or openai, not {other:?}"),
            None => None,
        };
        let anthropic_key = env(&["PARACHUTE_API_KEY", "ANTHROPIC_AUTH_TOKEN", "ANTHROPIC_API_KEY"]);
        let openai_key = env(&["PARACHUTE_API_KEY", "OPENAI_API_KEY"]);
        let api = api.unwrap_or(
            if env(&["PARACHUTE_API_KEY", "ANTHROPIC_AUTH_TOKEN", "ANTHROPIC_API_KEY"]).is_some() {
                Api::Anthropic
            } else {
                Api::OpenAi
            },
        );
        let (base, key, default_model) = match api {
            Api::Anthropic => (
                env(&["PARACHUTE_BASE_URL", "ANTHROPIC_BASE_URL"])
                    .unwrap_or_else(|| "https://api.anthropic.com".into()),
                anthropic_key,
                "claude-sonnet-5-5",
            ),
            Api::OpenAi => (
                env(&["PARACHUTE_BASE_URL", "OPENAI_BASE_URL"])
                    .unwrap_or_else(|| "https://api.openai.com".into()),
                openai_key,
                "gpt-6.3-astra",
            ),
        };
        let key = key.context(
            "no model key: set PARACHUTE_API_KEY (and PARACHUTE_BASE_URL, PARACHUTE_MODEL), or ANTHROPIC_API_KEY, or OPENAI_API_KEY",
        )?;
        let model = model_override
            .map(String::from)
            .or_else(|| env(&["PARACHUTE_MODEL", "ANTHROPIC_MODEL"]))
            .unwrap_or_else(|| default_model.into());
        Ok(Self::new(api, &base, &key, &model))
    }

    /// A client from explicit settings, for hosts that have no environment (the Android app).
    pub fn new(api: Api, base_url: &str, key: &str, model: &str) -> Self {
        Self {
            api,
            base_url: base_url.trim().trim_end_matches('/').to_string(),
            key: key.trim().to_string(),
            model: model.trim().to_string(),
            max_tokens: 4096,
            agent: ureq::AgentBuilder::new()
                .timeout(Duration::from_secs(180))
                .build(),
        }
    }
}

impl Model for HttpModel {
    fn name(&self) -> String {
        self.model.clone()
    }

    fn complete(&self, system: &str, messages: &[Msg]) -> Result<Reply> {
        let start = std::time::Instant::now();
        let msgs: Vec<Value> = messages
            .iter()
            .map(|m| json!({"role": if m.user {"user"} else {"assistant"}, "content": m.text}))
            .collect();
        let (url, body) = match self.api {
            Api::Anthropic => (
                format!("{}/v1/messages", self.base_url),
                json!({
                    "model": self.model,
                    "max_tokens": self.max_tokens,
                    // The stable prefix is cached; the observation goes last.
                    "system": [{"type": "text", "text": system, "cache_control": {"type": "ephemeral"}}],
                    "messages": msgs,
                }),
            ),
            Api::OpenAi => {
                let mut all = vec![json!({"role": "system", "content": system})];
                all.extend(msgs);
                (
                    format!("{}/v1/chat/completions", self.base_url.trim_end_matches("/v1")),
                    json!({"model": self.model, "max_tokens": self.max_tokens, "messages": all}),
                )
            }
        };
        let mut req = self.agent.post(&url).set("content-type", "application/json");
        req = match self.api {
            Api::Anthropic => req
                .set("x-api-key", &self.key)
                .set("authorization", &format!("Bearer {}", self.key))
                .set("anthropic-version", "2023-06-01"),
            Api::OpenAi => req.set("authorization", &format!("Bearer {}", self.key)),
        };
        let resp = match req.send_json(body) {
            Ok(r) => r,
            Err(ureq::Error::Status(code, r)) => {
                let text = r.into_string().unwrap_or_default();
                bail!(
                    "model call failed: HTTP {code}: {}",
                    text.chars().take(400).collect::<String>()
                );
            }
            Err(e) => bail!("model call failed: {e}"),
        };
        let v: Value = resp.into_json()?;
        let ms = start.elapsed().as_millis() as u64;
        Ok(match self.api {
            Api::Anthropic => Reply {
                text: v["content"]
                    .as_array()
                    .map(|blocks| {
                        blocks
                            .iter()
                            .filter_map(|b| b["text"].as_str())
                            .collect::<Vec<_>>()
                            .join("")
                    })
                    .unwrap_or_default(),
                input_tokens: v["usage"]["input_tokens"].as_u64().unwrap_or(0)
                    + v["usage"]["cache_read_input_tokens"].as_u64().unwrap_or(0)
                    + v["usage"]["cache_creation_input_tokens"].as_u64().unwrap_or(0),
                output_tokens: v["usage"]["output_tokens"].as_u64().unwrap_or(0),
                ms,
            },
            Api::OpenAi => Reply {
                text: v["choices"][0]["message"]["content"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
                input_tokens: v["usage"]["prompt_tokens"].as_u64().unwrap_or(0),
                output_tokens: v["usage"]["completion_tokens"].as_u64().unwrap_or(0),
                ms,
            },
        })
    }
}

/// Pull the first JSON object out of a reply that may have prose or code fences around it.
pub fn extract_json(text: &str) -> Option<Value> {
    let start = text.find('{')?;
    // Try progressively shorter endings so trailing prose doesn't break parsing.
    let mut end = text.len();
    while let Some(pos) = text[..end].rfind('}') {
        if pos < start {
            break;
        }
        if let Ok(v) = serde_json::from_str::<Value>(&text[start..=pos]) {
            return Some(v);
        }
        end = pos;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn extracts_json_from_fenced_reply() {
        let v = extract_json("Sure:\n```json\n{\"done\": \"saved\"}\n```\nthanks").unwrap();
        assert_eq!(v["done"], "saved");
        assert!(extract_json("no json here").is_none());
    }
}
