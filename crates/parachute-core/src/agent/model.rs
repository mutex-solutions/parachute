//! Model clients behind one trait: Anthropic Messages and OpenAI-compatible chat.
use super::sse;
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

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
    /// Time from the request to the first reply text, when the reply was streamed.
    pub first_text_ms: Option<u64>,
    /// The reply hit the token limit, so its end is cut off.
    pub truncated: bool,
}

pub trait Model {
    fn complete(&self, system: &str, messages: &[Msg]) -> Result<Reply>;
    fn name(&self) -> String;

    /// Like [`Model::complete`], but hands each piece of reply text to `on_text` as it arrives.
    /// `on_text` returns false to stop reading; the reply so far is then returned. Models that
    /// cannot stream hand over the whole text once, which is what this default does.
    fn stream(&self, system: &str, messages: &[Msg], on_text: &mut dyn FnMut(&str) -> bool) -> Result<Reply> {
        let reply = self.complete(system, messages)?;
        on_text(&reply.text);
        Ok(reply)
    }
}

/// One HTTP agent for every model and checker call in the process, so connections (and TLS
/// sessions) are reused across calls and tasks, and [`HttpModel::prewarm`] can open one early.
pub fn http() -> ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT
        .get_or_init(|| {
            ureq::AgentBuilder::new()
                .timeout(Duration::from_secs(180))
                .max_idle_connections_per_host(4)
                .build()
        })
        .clone()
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
        }
    }

    /// Opens a connection to the model API ahead of the first call (for example when the user
    /// starts speaking), with a small authenticated GET. Errors are ignored: this is only a head start.
    pub fn prewarm(&self) -> u64 {
        let start = Instant::now();
        let url = format!("{}/v1/models", self.base_url.trim_end_matches("/v1"));
        let req = self.auth(http().get(&url)).timeout(Duration::from_secs(5));
        let resp = match req.call() {
            Ok(r) => Some(r),
            Err(ureq::Error::Status(_, r)) => Some(r),
            Err(_) => None,
        };
        // Reading the body to the end puts the connection back in the pool.
        if let Some(r) = resp {
            let _ = std::io::copy(
                &mut std::io::Read::take(r.into_reader(), 1 << 20),
                &mut std::io::sink(),
            );
        }
        start.elapsed().as_millis() as u64
    }

    fn auth(&self, req: ureq::Request) -> ureq::Request {
        match self.api {
            Api::Anthropic => req
                .set("x-api-key", &self.key)
                .set("authorization", &format!("Bearer {}", self.key))
                .set("anthropic-version", "2023-06-01"),
            Api::OpenAi => req.set("authorization", &format!("Bearer {}", self.key)),
        }
    }

    /// The URL and JSON body of one call.
    fn request(&self, system: &str, messages: &[Msg], stream: bool) -> (String, Value) {
        let msgs: Vec<Value> = messages
            .iter()
            .map(|m| json!({"role": if m.user {"user"} else {"assistant"}, "content": m.text}))
            .collect();
        match self.api {
            Api::Anthropic => {
                let mut body = json!({
                    "model": self.model,
                    "max_tokens": self.max_tokens,
                    // The stable prefix is cached; the observation goes last.
                    "system": [{"type": "text", "text": system, "cache_control": {"type": "ephemeral"}}],
                    "messages": msgs,
                });
                if stream {
                    body["stream"] = json!(true);
                }
                (format!("{}/v1/messages", self.base_url), body)
            }
            Api::OpenAi => {
                let mut all = vec![json!({"role": "system", "content": system})];
                all.extend(msgs);
                let mut body = json!({"model": self.model, "max_tokens": self.max_tokens, "messages": all});
                if stream {
                    body["stream"] = json!(true);
                    body["stream_options"] = json!({"include_usage": true});
                }
                (
                    format!("{}/v1/chat/completions", self.base_url.trim_end_matches("/v1")),
                    body,
                )
            }
        }
    }

    fn send(&self, url: &str, body: Value) -> Result<ureq::Response> {
        let req = self.auth(http().post(url).set("content-type", "application/json"));
        match req.send_json(body) {
            Ok(r) => Ok(r),
            Err(ureq::Error::Status(code, r)) => {
                let text = r.into_string().unwrap_or_default();
                bail!(
                    "model call failed: HTTP {code}: {}",
                    text.chars().take(400).collect::<String>()
                );
            }
            Err(e) => bail!("model call failed: {e}"),
        }
    }

    /// One streamed call. `got_text` is set once any reply text was handed to `on_text`.
    fn stream_once(
        &self,
        system: &str,
        messages: &[Msg],
        on_text: &mut dyn FnMut(&str) -> bool,
        got_text: &mut bool,
    ) -> Result<Reply> {
        let start = Instant::now();
        let (url, body) = self.request(system, messages, true);
        let resp = self.send(&url, body)?;
        if !resp.content_type().contains("event-stream") {
            // A server that ignores "stream" answers with one JSON body.
            let v: Value = resp.into_json()?;
            let mut reply = self.parse(&v, start.elapsed().as_millis() as u64);
            reply.first_text_ms = Some(reply.ms);
            *got_text = true;
            on_text(&reply.text);
            return Ok(reply);
        }
        let mut reply = Reply::default();
        let reader = std::io::BufReader::new(resp.into_reader());
        let api = self.api;
        let saw = sse::read(reader, |data| {
            let events = match api {
                Api::Anthropic => sse::anthropic(data)?,
                Api::OpenAi => sse::openai(data)?,
            };
            for ev in events {
                match ev {
                    sse::Event::Text(t) => {
                        reply
                            .first_text_ms
                            .get_or_insert(start.elapsed().as_millis() as u64);
                        reply.text.push_str(&t);
                        *got_text = true;
                        if !on_text(&t) {
                            return Ok(false);
                        }
                    }
                    sse::Event::Usage { input, output } => {
                        reply.input_tokens = input.unwrap_or(reply.input_tokens);
                        reply.output_tokens = output.unwrap_or(reply.output_tokens);
                    }
                    sse::Event::Truncated => reply.truncated = true,
                    sse::Event::Done => return Ok(false),
                    sse::Event::Other => {}
                }
            }
            Ok(true)
        })?;
        if !saw {
            bail!("model call failed: the stream carried no events");
        }
        reply.ms = start.elapsed().as_millis() as u64;
        Ok(reply)
    }

    fn parse(&self, v: &Value, ms: u64) -> Reply {
        match self.api {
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
                truncated: v["stop_reason"].as_str() == Some("max_tokens"),
                ..Reply::default()
            },
            Api::OpenAi => Reply {
                text: v["choices"][0]["message"]["content"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
                input_tokens: v["usage"]["prompt_tokens"].as_u64().unwrap_or(0),
                output_tokens: v["usage"]["completion_tokens"].as_u64().unwrap_or(0),
                ms,
                truncated: v["choices"][0]["finish_reason"].as_str() == Some("length"),
                ..Reply::default()
            },
        }
    }
}

impl Model for HttpModel {
    fn name(&self) -> String {
        self.model.clone()
    }

    fn complete(&self, system: &str, messages: &[Msg]) -> Result<Reply> {
        let start = Instant::now();
        let (url, body) = self.request(system, messages, false);
        let v: Value = self.send(&url, body)?.into_json()?;
        Ok(self.parse(&v, start.elapsed().as_millis() as u64))
    }

    fn stream(&self, system: &str, messages: &[Msg], on_text: &mut dyn FnMut(&str) -> bool) -> Result<Reply> {
        let start = Instant::now();
        let mut got_text = false;
        match self.stream_once(system, messages, on_text, &mut got_text) {
            // One retry after a network blip, only while nothing of the reply has been used
            // (freefall's rule): a step that already ran must never run twice.
            Err(e) if !got_text && !format!("{e:#}").contains("HTTP 4") => {
                let mut reply = self.stream_once(system, messages, on_text, &mut got_text)?;
                reply.ms = start.elapsed().as_millis() as u64;
                Ok(reply)
            }
            other => other,
        }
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
