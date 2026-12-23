//! Model clients behind one trait: Anthropic Messages and OpenAI-compatible chat.
use super::{http_error, sse};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::sync::OnceLock;
use std::sync::mpsc::{self, RecvTimeoutError};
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

    /// Work that opens this model's connection ahead of its first call, to run on any thread.
    fn warmer(&self) -> Option<Warmer> {
        None
    }

    /// Like [`Model::complete`], but hands each piece of reply text to `on_text` as it arrives.
    /// `on_text` returns false to stop reading; the reply so far is then returned. Models that
    /// cannot stream hand over the whole text once, which is what this default does.
    fn stream(&self, system: &str, messages: &[Msg], on_text: &mut dyn FnMut(&str) -> bool) -> Result<Reply> {
        let reply = self.complete(system, messages)?;
        on_text(&reply.text);
        Ok(reply)
    }
}

/// Opens a connection ahead of time; see [`Model::warmer`] and [`super::decider::Decider::warmer`].
pub type Warmer = Box<dyn FnOnce() + Send>;

/// GETs `url` with `headers` on the shared agent and reads the body, so the connection
/// (TCP and TLS) is left open in the pool for the real call. Errors are ignored.
pub fn warm(url: &str, headers: &[(&str, String)]) -> u64 {
    let start = Instant::now();
    let mut req = http().get(url).timeout(Duration::from_secs(5));
    for (k, v) in headers {
        req = req.set(k, v);
    }
    let resp = match req.call() {
        Ok(r) | Err(ureq::Error::Status(_, r)) => Some(r),
        Err(_) => None,
    };
    if let Some(r) = resp {
        let _ = std::io::copy(
            &mut std::io::Read::take(r.into_reader(), 1 << 20),
            &mut std::io::sink(),
        );
    }
    start.elapsed().as_millis() as u64
}

/// How long a call may take in all, however lively it is.
const CALL_LIMIT: Duration = Duration::from_secs(180);
/// How long a call that is not streamed may take: a checker's verdict or a plan is short.
const WHOLE_REPLY_LIMIT: Duration = Duration::from_secs(60);
/// How long a streamed call may be silent (see [`HttpModel::silence`]).
const SILENCE: [Duration; 2] = [Duration::from_secs(30), Duration::from_secs(90)];

/// One HTTP agent for every model and checker call in the process, so connections (and TLS
/// sessions) are reused across calls and tasks, and [`HttpModel::prewarm`] can open one early.
pub fn http() -> ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT
        .get_or_init(|| {
            ureq::AgentBuilder::new()
                .timeout_connect(Duration::from_secs(10))
                .timeout(CALL_LIMIT)
                .max_idle_connections_per_host(4)
                // A model API has no reason to redirect, and ureq would send `x-api-key` along
                // to any host the answer names.
                .redirects(0)
                .build()
        })
        .clone()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Api {
    Anthropic,
    OpenAi,
}

#[derive(Clone)]
pub struct HttpModel {
    pub api: Api,
    pub base_url: String,
    pub key: String,
    pub model: String,
    pub max_tokens: u32,
    /// How long the server may send nothing at all, for the first try of a streamed call and for
    /// its retry. A network that went away is noticed after the first; a server that needs longer
    /// before its first byte still gets the second. Keep-alive lines count as life.
    pub silence: [Duration; 2],
}

/// The API style when none is chosen. A generic key with no endpoint could be anyone's: unless
/// the key itself says whose it is, this is an error rather than a guess that hands the key to
/// the wrong vendor.
fn guess_api(get: &impl Fn(&[&str]) -> Option<String>) -> Result<Api> {
    let base = get(&["PARACHUTE_BASE_URL"]);
    if let Some(api) = base.as_deref().and_then(vendor_of) {
        return Ok(api);
    }
    let Some(key) = get(&["PARACHUTE_API_KEY"]) else {
        let anthropic = vendor_key(Api::Anthropic, get).is_some();
        return Ok(if anthropic { Api::Anthropic } else { Api::OpenAi });
    };
    if base.is_some() {
        // The user named the server, so the key goes there in either style.
        return Ok(Api::Anthropic);
    }
    let key = key.trim();
    if key.starts_with("sk-ant-") {
        return Ok(Api::Anthropic);
    }
    if key.starts_with("sk-proj-") || key.starts_with("sk-svcacct-") {
        return Ok(Api::OpenAi);
    }
    match (get(&["ANTHROPIC_BASE_URL"]), get(&["OPENAI_BASE_URL"])) {
        (Some(_), None) => Ok(Api::Anthropic),
        (None, Some(_)) => Ok(Api::OpenAi),
        _ => bail!(
            "cannot tell whose key this is: choose the API style (parachute config set model.provider openai, or anthropic; or PARACHUTE_API)"
        ),
    }
}

/// The variables a vendor's own tools read, for its key and for its address.
const fn vendor_vars(api: Api) -> (&'static [&'static str], &'static str) {
    match api {
        Api::Anthropic => (
            &["ANTHROPIC_AUTH_TOKEN", "ANTHROPIC_API_KEY"],
            "ANTHROPIC_BASE_URL",
        ),
        Api::OpenAi => (&["OPENAI_API_KEY"], "OPENAI_BASE_URL"),
    }
}

/// The variable that holds a vendor's key, and the key.
type NamedKey = (&'static str, String);

fn named(get: &impl Fn(&[&str]) -> Option<String>, names: &[&'static str]) -> Option<NamedKey> {
    names.iter().find_map(|n| Some((*n, get(&[*n])?)))
}

/// The key in a vendor's own variable, when the model address is that vendor's: its public host,
/// or the address its own variable names. `OPENAI_API_KEY` is exported for other programs too, so
/// it says nothing about a server that was set up for Parachute alone (Ollama, a gateway).
fn vendor_key(api: Api, get: &impl Fn(&[&str]) -> Option<String>) -> Option<NamedKey> {
    let (keys, address) = vendor_vars(api);
    let bare = |url: String| {
        let url = url.trim().trim_end_matches('/');
        url.trim_end_matches("/v1").trim_end_matches('/').to_string()
    };
    if let Some(base) = get(&["PARACHUTE_BASE_URL"])
        && vendor_of(&base) != Some(api)
        && get(&[address]).map(bare) != Some(bare(base))
    {
        return None;
    }
    named(get, keys)
}

/// The vendor whose own host `url` names.
pub fn vendor_of(url: &str) -> Option<Api> {
    let rest = url.trim().split_once("://").map_or(url.trim(), |(_, r)| r);
    let authority = rest.split(['/', '\\', '?', '#']).next()?;
    let host = authority
        .rsplit('@')
        .next()?
        .split(':')
        .next()?
        .to_ascii_lowercase();
    let of = |domain: &str| host == domain || host.ends_with(&format!(".{domain}"));
    if of("anthropic.com") {
        Some(Api::Anthropic)
    } else if of("openai.com") {
        Some(Api::OpenAi)
    } else {
        None
    }
}

impl HttpModel {
    /// [`HttpModel::resolve`] over the process environment.
    pub fn from_env(model_override: Option<&str>) -> Result<Self> {
        Self::resolve(|n| std::env::var(n).ok(), model_override)
    }

    /// Which API, endpoint, key and model the settings mean. Runs, the check model, prewarming,
    /// `parachute doctor` and the Settings window all ask here, so a key is only ever sent to
    /// the vendor a run would send it to. `var` looks up a variable; first match wins:
    /// PARACHUTE_BASE_URL / PARACHUTE_API_KEY / PARACHUTE_MODEL / PARACHUTE_API (anthropic|openai),
    /// then ANTHROPIC_BASE_URL + ANTHROPIC_AUTH_TOKEN or ANTHROPIC_API_KEY,
    /// then OPENAI_BASE_URL + OPENAI_API_KEY. A vendor's key is left out when PARACHUTE_BASE_URL
    /// is someone else's address.
    pub fn resolve(var: impl Fn(&str) -> Option<String>, model_override: Option<&str>) -> Result<Self> {
        let get = |names: &[&str]| names.iter().find_map(|n| var(n).filter(|v| !v.trim().is_empty()));
        let api = match get(&["PARACHUTE_API"]).as_deref().map(str::trim) {
            Some("openai") => Api::OpenAi,
            Some("anthropic") => Api::Anthropic,
            None | Some("auto") => guess_api(&get)?,
            Some(other) => bail!("PARACHUTE_API must be anthropic or openai, not {other:?}"),
        };
        let (base, default_model) = match api {
            Api::Anthropic => (
                get(&["PARACHUTE_BASE_URL", "ANTHROPIC_BASE_URL"])
                    .unwrap_or_else(|| "https://api.anthropic.com".into()),
                "claude-sonnet-5-5",
            ),
            Api::OpenAi => (
                get(&["PARACHUTE_BASE_URL", "OPENAI_BASE_URL"])
                    .unwrap_or_else(|| "https://api.openai.com".into()),
                "gpt-6.3-astra",
            ),
        };
        let key = get(&["PARACHUTE_API_KEY"]).or_else(|| Some(vendor_key(api, &get)?.1));
        // A server of one's own (Ollama, llama.cpp) often wants no key.
        let own_server = api == Api::OpenAi && get(&["PARACHUTE_BASE_URL", "OPENAI_BASE_URL"]).is_some();
        let key = key.or_else(|| own_server.then(String::new)).context(
            "no model key: set PARACHUTE_API_KEY (and PARACHUTE_BASE_URL, PARACHUTE_MODEL), or ANTHROPIC_API_KEY, or OPENAI_API_KEY",
        )?;
        let model = model_override
            .map(String::from)
            .or_else(|| get(&["PARACHUTE_MODEL"]))
            // Claude Code's variable, and a Claude model: not for another vendor's endpoint.
            .or_else(|| get(&["ANTHROPIC_MODEL"]).filter(|_| api == Api::Anthropic))
            .unwrap_or_else(|| default_model.into());
        Ok(Self::new(api, &base, &key, &model))
    }

    /// The key a run takes from a vendor's own variable, because PARACHUTE_API_KEY has none.
    pub fn vendor_key(api: Api, var: impl Fn(&str) -> Option<String>) -> Option<NamedKey> {
        let get = |names: &[&str]| names.iter().find_map(|n| var(n).filter(|v| !v.trim().is_empty()));
        if get(&["PARACHUTE_API_KEY"]).is_some() {
            return None;
        }
        vendor_key(api, &get)
    }

    /// The variable with a vendor's key that is not sent, because PARACHUTE_BASE_URL is not that
    /// vendor's address, when no other key is set.
    pub fn withheld_key(var: impl Fn(&str) -> Option<String>) -> Option<&'static str> {
        let get = |names: &[&str]| names.iter().find_map(|n| var(n).filter(|v| !v.trim().is_empty()));
        let both = [Api::OpenAi, Api::Anthropic];
        if get(&["PARACHUTE_API_KEY"]).is_some() || both.iter().any(|a| vendor_key(*a, &get).is_some()) {
            return None;
        }
        both.iter()
            .find_map(|a| named(&get, vendor_vars(*a).0))
            .map(|(name, _)| name)
    }

    /// A client from explicit settings, for hosts that have no environment (the Android app).
    pub fn new(api: Api, base_url: &str, key: &str, model: &str) -> Self {
        Self {
            api,
            base_url: base_url.trim().trim_end_matches('/').to_string(),
            key: key.trim().to_string(),
            model: model.trim().to_string(),
            max_tokens: 4096,
            silence: SILENCE,
        }
    }

    /// Opens a connection to the model API ahead of the first call (for example when the user
    /// starts speaking), with a small authenticated GET. Returns the time it took.
    pub fn prewarm(&self) -> u64 {
        self.warm_fn()()
    }

    fn warm_fn(&self) -> impl FnOnce() -> u64 + Send + 'static {
        let (url, headers) = self.models_request();
        move || warm(&url, &headers)
    }

    /// The URL and headers of `GET /v1/models`: it proves the endpoint and the key, and spends
    /// no tokens.
    pub fn models_request(&self) -> (String, Vec<(&'static str, String)>) {
        let url = format!("{}/v1/models", self.base_url.trim_end_matches("/v1"));
        (url, self.auth_headers())
    }

    fn auth_headers(&self) -> Vec<(&'static str, String)> {
        let bearer = ("authorization", format!("Bearer {}", self.key));
        match self.api {
            Api::Anthropic => vec![
                ("x-api-key", self.key.clone()),
                bearer,
                ("anthropic-version", "2023-06-01".to_string()),
            ],
            Api::OpenAi if self.key.is_empty() => vec![],
            Api::OpenAi => vec![bearer],
        }
    }

    fn auth(&self, req: ureq::Request) -> ureq::Request {
        self.auth_headers()
            .iter()
            .fold(req, |req, (name, value)| req.set(name, value))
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
                (
                    format!("{}/v1/messages", self.base_url.trim_end_matches("/v1")),
                    body,
                )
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

    fn send(&self, url: &str, body: Value, limit: Duration) -> Result<ureq::Response> {
        let req = self
            .auth(http().post(url).set("content-type", "application/json"))
            .timeout(limit);
        match req.send_json(body) {
            Ok(r) if r.status() < 300 => Ok(r),
            // A redirect, which is not followed (see [`http`]), comes back as `Ok`.
            Ok(r) | Err(ureq::Error::Status(_, r)) => {
                let code = r.status();
                let text = r.into_string().unwrap_or_default();
                bail!("model call failed: {}", http_error::status(code, &text));
            }
            Err(ureq::Error::Transport(e)) => bail!("model call failed: {}", http_error::transport(&e)),
        }
    }

    /// One streamed call that ends when the server is silent for `silence`. `got_text` is set once
    /// any reply text was handed to `on_text`.
    ///
    /// The call runs on its own thread: ureq drops read timeouts on reused connections, so a
    /// socket limit would miss just the connection that died. An abandoned call ends unseen.
    fn stream_once(
        &self,
        system: &str,
        messages: &[Msg],
        silence: Duration,
        on_text: &mut dyn FnMut(&str) -> bool,
        got_text: &mut bool,
    ) -> Result<Reply> {
        enum Piece {
            Alive,
            Text(String),
            End(Result<Reply>),
        }
        let start = Instant::now();
        let (tx, rx) = mpsc::channel();
        let (me, system, messages) = (self.clone(), system.to_string(), messages.to_vec());
        std::thread::Builder::new()
            .name("parachute-model".into())
            .spawn(move || {
                let end = me.stream_here(
                    &system,
                    &messages,
                    &|| {
                        let _ = tx.send(Piece::Alive);
                    },
                    // False once nobody reads any more: the call then ends at its next text.
                    &mut |t| tx.send(Piece::Text(t.to_string())).is_ok(),
                );
                let _ = tx.send(Piece::End(end));
            })?;
        let mut seen = Reply::default();
        loop {
            match rx.recv_timeout(silence) {
                Ok(Piece::Alive) => {}
                Ok(Piece::Text(t)) => {
                    *got_text = true;
                    seen.ms = start.elapsed().as_millis() as u64;
                    seen.first_text_ms.get_or_insert(seen.ms);
                    seen.text.push_str(&t);
                    if !on_text(&t) {
                        return Ok(seen);
                    }
                }
                Ok(Piece::End(end)) => return end,
                Err(RecvTimeoutError::Timeout) => {
                    bail!("model call failed: no answer for {} s", silence.as_secs_f32())
                }
                Err(RecvTimeoutError::Disconnected) => bail!("model call failed: it ended without a reply"),
            }
        }
    }

    /// The streamed call itself. `alive` is called for every sign of life from the server.
    fn stream_here(
        &self,
        system: &str,
        messages: &[Msg],
        alive: &dyn Fn(),
        on_text: &mut dyn FnMut(&str) -> bool,
    ) -> Result<Reply> {
        let start = Instant::now();
        let (url, body) = self.request(system, messages, true);
        let resp = self.send(&url, body, CALL_LIMIT)?;
        alive();
        if !resp.content_type().contains("event-stream") {
            // A server that ignores "stream" answers with one JSON body.
            let v: Value = resp.into_json()?;
            let mut reply = self.parse(&v, start.elapsed().as_millis() as u64);
            reply.first_text_ms = Some(reply.ms);
            on_text(&reply.text);
            return Ok(reply);
        }
        let mut reply = Reply::default();
        let reader = std::io::BufReader::new(Beating(resp.into_reader(), alive));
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

/// A reader that reports each piece it reads, also the ones that carry no event.
struct Beating<'a, R>(R, &'a dyn Fn());

impl<R: std::io::Read> std::io::Read for Beating<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.0.read(buf)?;
        if n > 0 {
            (self.1)();
        }
        Ok(n)
    }
}

impl Model for HttpModel {
    fn name(&self) -> String {
        self.model.clone()
    }

    fn warmer(&self) -> Option<Warmer> {
        let f = self.warm_fn();
        Some(Box::new(move || {
            f();
        }))
    }

    fn complete(&self, system: &str, messages: &[Msg]) -> Result<Reply> {
        let start = Instant::now();
        let (url, body) = self.request(system, messages, false);
        let v: Value = self.send(&url, body, WHOLE_REPLY_LIMIT)?.into_json()?;
        Ok(self.parse(&v, start.elapsed().as_millis() as u64))
    }

    fn stream(&self, system: &str, messages: &[Msg], on_text: &mut dyn FnMut(&str) -> bool) -> Result<Reply> {
        let start = Instant::now();
        let mut got_text = false;
        match self.stream_once(system, messages, self.silence[0], on_text, &mut got_text) {
            // One retry after a network blip, only while nothing of the reply has been used
            // (freefall's rule): a step that already ran must never run twice.
            Err(e) if !got_text && !rejected(&e) => {
                let lost = start.elapsed().as_millis() as u64;
                let mut reply =
                    self.stream_once(system, messages, self.silence[1], on_text, &mut got_text)?;
                reply.first_text_ms = reply.first_text_ms.map(|t| t + lost);
                reply.ms = start.elapsed().as_millis() as u64;
                Ok(reply)
            }
            other => other,
        }
    }
}

/// True if the endpoint refused the request itself (an HTTP 4xx such as a wrong key or an unknown
/// model), so the same call would fail again. "Too many requests" (429) and a request timeout (408)
/// are passing states, like a 5xx or a network error: worth one more try, and no reason to give
/// up on a model for good.
fn rejected(e: &anyhow::Error) -> bool {
    let text = format!("{e:#}");
    // Only the status of the answer itself, which comes first: the body after it may quote another.
    let code = text
        .split_once("HTTP ")
        .and_then(|(_, rest)| rest.get(..3)?.parse::<u16>().ok());
    code.is_some_and(|c| (400..500).contains(&c) && c != 429 && c != 408)
}

/// A faster model for the final "is it done?" check, for endpoints where one is known.
/// Measured on the lab gateway (VERIFY_SYSTEM prompt, 6 calls each): deepseek-v41-flash answered
/// in 0.96 s median (1.7 s on a screen that is not done) against 1.9 s for gpt-6.1-terra and
/// 3.3 s for gpt-6.3-astra, with the same verdicts. Returns None when the planner is that model.
pub fn default_check_model(base_url: &str, planner: &str) -> Option<&'static str> {
    let fast = if base_url.contains("api.anthropic.com") {
        "claude-haiku-5-5"
    } else if base_url.contains("api.openai.com") {
        return None;
    } else {
        // Gateways: Fallback switches to the planner if this one is not served.
        "deepseek-v41-flash"
    };
    (fast != planner).then_some(fast)
}

/// Tries `first`; if its endpoint rejects it (an HTTP 4xx, e.g. an unknown model), uses `then`
/// from then on. Other errors use `then` for that call only.
pub struct Fallback {
    pub first: Box<dyn Model + Send + Sync>,
    pub then: Box<dyn Model + Send + Sync>,
    rejected: std::sync::atomic::AtomicBool,
}

impl Fallback {
    pub fn new(first: Box<dyn Model + Send + Sync>, then: Box<dyn Model + Send + Sync>) -> Self {
        Self {
            first,
            then,
            rejected: std::sync::atomic::AtomicBool::new(false),
        }
    }
}

impl Model for Fallback {
    fn warmer(&self) -> Option<Warmer> {
        self.first.warmer()
    }

    fn name(&self) -> String {
        if self.rejected.load(std::sync::atomic::Ordering::Relaxed) {
            self.then.name()
        } else {
            self.first.name()
        }
    }

    fn complete(&self, system: &str, messages: &[Msg]) -> Result<Reply> {
        use std::sync::atomic::Ordering;
        if !self.rejected.load(Ordering::Relaxed) {
            match self.first.complete(system, messages) {
                Ok(r) => return Ok(r),
                Err(e) if rejected(&e) => self.rejected.store(true, Ordering::Relaxed),
                Err(_) => {}
            }
        }
        self.then.complete(system, messages)
    }
}

/// Pull the first JSON object out of a reply that may have prose or code fences around it.
pub fn extract_json(text: &str) -> Option<Value> {
    serde_json::from_str(json_object(text)?).ok()
}

/// The source text of that object. A `{` without a quoted key after it is prose ("the {role}
/// query"); a `{` with one is the reply, so when it is broken nothing further in is taken instead.
pub fn json_object(text: &str) -> Option<&str> {
    let mut empty = None;
    for (start, _) in text.match_indices('{') {
        let rest = &text[start..];
        let mut values = serde_json::Deserializer::from_str(rest).into_iter::<&serde_json::value::RawValue>();
        let whole = match values.next() {
            Some(Ok(v)) => Some(v.get()),
            _ => None,
        };
        let inner = rest[1..].trim_start();
        if inner.starts_with('}') {
            empty = empty.or(whole);
        } else if starts_with_key(inner) {
            return whole;
        }
    }
    empty
}

/// True when `text` starts with a JSON string and a colon.
fn starts_with_key(text: &str) -> bool {
    let mut key = serde_json::Deserializer::from_str(text).into_iter::<String>();
    text.starts_with('"')
        && match key.next() {
            Some(Ok(_)) => text[key.byte_offset()..].trim_start().starts_with(':'),
            _ => false,
        }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolved(vars: &[(&str, &str)]) -> Result<(Api, String)> {
        let var = |n: &str| vars.iter().find(|(k, _)| *k == n).map(|(_, v)| v.to_string());
        HttpModel::resolve(var, None).map(|m| (m.api, m.base_url))
    }

    #[test]
    fn a_generic_key_is_not_sent_to_a_guessed_vendor() {
        const KEY: &str = "PARACHUTE_API_KEY";
        let anthropic = (Api::Anthropic, "https://api.anthropic.com".to_string());
        let openai = (Api::OpenAi, "https://api.openai.com".to_string());
        let e = resolved(&[(KEY, "made-up")]).unwrap_err().to_string();
        assert!(e.contains("model.provider") && !e.contains("made-up"), "{e}");
        // A choice, or a key that says whose it is.
        assert_eq!(
            resolved(&[(KEY, "made-up"), ("PARACHUTE_API", "openai")]).unwrap(),
            openai
        );
        assert_eq!(resolved(&[(KEY, "sk-ant-made-up")]).unwrap(), anthropic);
        assert_eq!(resolved(&[(KEY, "sk-proj-made-up")]).unwrap(), openai);
        // The vendors' own variables.
        assert_eq!(resolved(&[("ANTHROPIC_API_KEY", "made-up")]).unwrap(), anthropic);
        assert_eq!(resolved(&[("OPENAI_API_KEY", "made-up")]).unwrap(), openai);
        // The endpoint decides, by its host and not by what else the URL contains.
        let at = |url| {
            resolved(&[(KEY, "made-up"), ("PARACHUTE_BASE_URL", url)])
                .unwrap()
                .0
        };
        assert_eq!(at("https://api.openai.com/v1"), Api::OpenAi);
        assert_eq!(at("https://api.anthropic.com"), Api::Anthropic);
        assert_eq!(vendor_of("https://gw.example/anthropic.com"), None);
        assert_eq!(vendor_of("https://api.openai.com@gw.example"), None);
        assert_eq!(vendor_of("https://gw.example\\@api.openai.com"), None);
    }

    /// A key exported for other programs went to the local server that was set up without one.
    #[test]
    fn a_vendors_key_goes_only_to_that_vendors_address() {
        let sent = |vars: &[(&str, &str)]| {
            let var = |n: &str| vars.iter().find(|(k, _)| *k == n).map(|(_, v)| v.to_string());
            let m = HttpModel::resolve(var, None).unwrap();
            (m.api, m.key, HttpModel::withheld_key(var))
        };
        const LOCAL: (&str, &str) = ("PARACHUTE_BASE_URL", "http://localhost:11434/v1");
        const OPENAI: (&str, &str) = ("OPENAI_API_KEY", "made-up-openai");
        const ANTHROPIC: (&str, &str) = ("ANTHROPIC_API_KEY", "made-up-anthropic");
        let none = |withheld| (Api::OpenAi, String::new(), Some(withheld));
        assert_eq!(sent(&[LOCAL, OPENAI]), none("OPENAI_API_KEY"));
        assert_eq!(
            sent(&[LOCAL, OPENAI, ("PARACHUTE_API", "openai")]),
            none("OPENAI_API_KEY")
        );
        // Nor does such a key decide how the server is spoken to.
        assert_eq!(sent(&[LOCAL, ANTHROPIC]), none("ANTHROPIC_API_KEY"));
        // Another vendor's address, and one that only looks right.
        for url in ["https://api.anthropic.com.example", "https://api.openai.com"] {
            assert!(
                sent(&[("PARACHUTE_BASE_URL", url), ANTHROPIC]).1.is_empty(),
                "{url}"
            );
        }
        // Its own address, or the one its own variable names.
        let openai = (Api::OpenAi, "made-up-openai".to_string(), None);
        assert_eq!(sent(&[OPENAI]), openai);
        assert_eq!(
            sent(&[OPENAI, ("PARACHUTE_BASE_URL", "https://api.openai.com/v1")]),
            openai
        );
        assert_eq!(sent(&[OPENAI, ("OPENAI_BASE_URL", "https://gw.example")]), openai);
        assert_eq!(
            sent(&[LOCAL, OPENAI, ("OPENAI_BASE_URL", "http://localhost:11434/")]),
            openai
        );
        // Parachute's own key always goes to the address the user chose.
        assert_eq!(
            sent(&[
                LOCAL,
                OPENAI,
                ("PARACHUTE_API", "openai"),
                ("PARACHUTE_API_KEY", "mine")
            ])
            .1,
            "mine"
        );
    }

    #[test]
    fn a_rejected_fast_model_falls_back_for_good() {
        struct Fixed(&'static str, bool);
        impl Model for Fixed {
            fn name(&self) -> String {
                self.0.into()
            }
            fn complete(&self, _: &str, _: &[Msg]) -> Result<Reply> {
                if self.1 {
                    bail!("model call failed: HTTP 400: unknown model")
                }
                Ok(Reply {
                    text: self.0.into(),
                    ..Reply::default()
                })
            }
        }
        let f = Fallback::new(Box::new(Fixed("fast", true)), Box::new(Fixed("planner", false)));
        assert_eq!(f.complete("", &[]).unwrap().text, "planner");
        assert_eq!(f.name(), "planner");
        assert!(rejected(&anyhow::anyhow!(
            "model call failed: HTTP 404: no such model"
        )));
        for passing in [
            "HTTP 503: upstream HTTP 400 from a misconfigured route",
            "HTTP 429: slow down",
            "HTTP 408: timeout",
            "HTTP 503: busy",
            "connection reset",
        ] {
            assert!(
                !rejected(&anyhow::anyhow!("model call failed: {passing}")),
                "{passing}"
            );
        }
        let f = Fallback::new(Box::new(Fixed("fast", false)), Box::new(Fixed("planner", false)));
        assert_eq!(f.complete("", &[]).unwrap().text, "fast");
        assert_eq!(
            default_check_model("http://10.0.0.1:8317", "deepseek-v41-flash"),
            None
        );
        assert_eq!(
            default_check_model("https://api.anthropic.com", "claude-sonnet-5-5"),
            Some("claude-haiku-5-5")
        );
    }

    #[test]
    fn extracts_json_from_fenced_reply() {
        let v = extract_json("Sure:\n```json\n{\"done\": \"saved\"}\n```\nthanks").unwrap();
        assert_eq!(v["done"], "saved");
        assert!(extract_json("no json here").is_none());
    }

    /// A server that accepts calls and never answers; counts them.
    fn silent_server() -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", server.local_addr().unwrap());
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen = calls.clone();
        std::thread::spawn(move || {
            let mut open = Vec::new();
            for c in server.incoming() {
                seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                open.push(c);
            }
        });
        (url, calls)
    }

    #[test]
    fn a_dead_connection_is_given_up_after_a_short_silence() {
        let (url, calls) = silent_server();
        let mut m = HttpModel::new(Api::OpenAi, &url, "made-up", "m");
        // The real limits add up to two minutes at most.
        assert!(m.silence.iter().sum::<Duration>() <= Duration::from_secs(120));
        assert!(m.silence[0] <= Duration::from_secs(30));
        m.silence = [Duration::from_millis(150), Duration::from_millis(300)];
        let t = Instant::now();
        let e = m.stream("", &[], &mut |_| true).unwrap_err();
        assert!(t.elapsed() < Duration::from_secs(30), "{:?}", t.elapsed());
        assert!(format!("{e:#}").contains("no answer"), "{e:#}");
        // One try and one retry, on a new connection. The server may not have looked yet.
        while calls.load(std::sync::atomic::Ordering::SeqCst) < 2 && t.elapsed() < Duration::from_secs(60) {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    }

    #[test]
    fn a_slow_reply_that_shows_signs_of_life_is_not_cut() {
        use std::io::{Read, Write};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", server.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut c, _) = server.accept().unwrap();
            let _ = c.read(&mut [0; 4096]);
            let _ = c.write_all(
                b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n",
            );
            // Keep-alive comments while the model thinks.
            for _ in 0..8 {
                std::thread::sleep(Duration::from_millis(250));
                let _ = c.write_all(b": thinking\n\n");
            }
            let _ =
                c.write_all(b"data: {\"choices\":[{\"delta\":{\"content\":\"hi\"}}]}\n\ndata: [DONE]\n\n");
        });
        let mut m = HttpModel::new(Api::OpenAi, &url, "made-up", "m");
        // Shorter than the 2 s the reply takes, much longer than one pause in it.
        m.silence = [Duration::from_millis(1500); 2];
        assert_eq!(m.stream("", &[], &mut |_| true).unwrap().text, "hi");
    }
}
