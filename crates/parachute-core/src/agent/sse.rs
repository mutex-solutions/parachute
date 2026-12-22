// SPDX-License-Identifier: Apache-2.0 AND MIT
// Ported to Rust from freefall 67d3757 (https://github.com/walidboulanouar/freefall),
// src/freefall/providers/_http.py `_sse_data`, providers/anthropic.py `stream` and
// providers/openai_compatible.py `stream`, Copyright (c) 2026 Freefall contributors.
// See NOTICE at the repository root.
//! Server-sent events from a model API, reduced to text deltas.
//!
//! The reader is tolerant in the same ways as freefall's: it accepts servers that omit the
//! blank line between events and stops at `data: [DONE]`. Each `data:` payload is decoded as
//! JSON and turned into an [`Event`] for the Anthropic Messages or OpenAI chat-completions shape.
use super::http_error::known_words;
use anyhow::{Result, bail};
use serde_json::Value;
use std::io::BufRead;

/// What one `data:` payload means to the caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Reply text to append.
    Text(String),
    /// Token counts, as far as the server has reported them.
    Usage { input: Option<u64>, output: Option<u64> },
    /// The reply hit the token limit: its last, cut-off part must not run.
    Truncated,
    /// The reply is complete.
    Done,
    /// Anything else (pings, block starts, reasoning deltas).
    Other,
}

/// Decodes one `data:` payload of an Anthropic Messages stream.
pub fn anthropic(data: &Value) -> Result<Vec<Event>> {
    Ok(match data["type"].as_str().unwrap_or("") {
        "content_block_delta" => match data["delta"]["type"].as_str() {
            Some("text_delta") => match data["delta"]["text"].as_str() {
                Some(t) if !t.is_empty() => vec![Event::Text(t.to_string())],
                Some(_) => vec![Event::Other],
                None => bail!("the model API sent an invalid text delta"),
            },
            _ => vec![Event::Other],
        },
        "message_start" => vec![Event::Usage {
            input: anthropic_input(&data["message"]["usage"]),
            output: None,
        }],
        "message_delta" => {
            let mut out = vec![Event::Usage {
                input: anthropic_input(&data["usage"]),
                output: data["usage"]["output_tokens"].as_u64(),
            }];
            if data["delta"]["stop_reason"].as_str() == Some("max_tokens") {
                out.push(Event::Truncated);
            }
            out
        }
        "message_stop" => vec![Event::Done],
        "error" => bail!(
            "model API error: {}",
            known_words(&data["error"].to_string(), "unknown")
        ),
        _ => vec![Event::Other],
    })
}

/// Input tokens of one call: the API counts those read from or written to its cache apart.
fn anthropic_input(usage: &Value) -> Option<u64> {
    let cached = ["cache_read_input_tokens", "cache_creation_input_tokens"]
        .iter()
        .filter_map(|k| usage[*k].as_u64())
        .fold(0u64, u64::saturating_add);
    Some(usage["input_tokens"].as_u64()?.saturating_add(cached))
}

/// Decodes one `data:` payload of an OpenAI chat-completions stream.
pub fn openai(data: &Value) -> Result<Vec<Event>> {
    if let Some(err) = data.get("error") {
        bail!("model API error: {}", known_words(&err.to_string(), "unknown"));
    }
    let mut out = Vec::new();
    for choice in data["choices"].as_array().into_iter().flatten() {
        if let Some(t) = choice["delta"]["content"].as_str()
            && !t.is_empty()
        {
            out.push(Event::Text(t.to_string()));
        }
        if choice["finish_reason"].as_str() == Some("length") {
            out.push(Event::Truncated);
        }
    }
    if data["usage"].is_object() {
        out.push(Event::Usage {
            input: data["usage"]["prompt_tokens"].as_u64(),
            output: data["usage"]["completion_tokens"].as_u64(),
        });
    }
    Ok(out)
}

/// Reads `data:` lines from `reader` and passes each decoded payload to `on_data`, until the
/// stream ends, `data: [DONE]` arrives, or `on_data` returns false. Returns whether any data came.
pub fn read(reader: impl BufRead, mut on_data: impl FnMut(&Value) -> Result<bool>) -> Result<bool> {
    let mut saw = false;
    for line in reader.lines() {
        let line = line?;
        let Some(data) = line.strip_prefix("data:") else {
            continue;
        };
        let data = data.trim();
        if data.is_empty() {
            continue;
        }
        if data == "[DONE]" {
            break;
        }
        saw = true;
        let v: Value = match serde_json::from_str(data) {
            Ok(v) => v,
            Err(e) => bail!("the model API sent an unreadable event: {e}"),
        };
        if !on_data(&v)? {
            break;
        }
    }
    Ok(saw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_anthropic_events_without_blank_lines() {
        let body = "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":7}}}\n\
            data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"{\\\"a\\\"\"}}\n\
            data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"hm\"}}\n\
            data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"max_tokens\"},\"usage\":{\"output_tokens\":3}}\n\
            data: {\"type\":\"message_stop\"}\n";
        let mut events = Vec::new();
        let saw = read(body.as_bytes(), |v| {
            events.extend(anthropic(v)?);
            Ok(true)
        })
        .unwrap();
        assert!(saw);
        assert!(events.contains(&Event::Text("{\"a\"".into())));
        assert!(events.contains(&Event::Truncated));
        assert!(events.contains(&Event::Usage {
            input: None,
            output: Some(3)
        }));
        assert_eq!(events.last(), Some(&Event::Done));
    }

    #[test]
    fn reads_openai_events_until_done() {
        let body = "data: {\"choices\":[{\"delta\":{\"content\":\"hi\"}}]}\n\n\
            data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"length\"}],\"usage\":{\"prompt_tokens\":5,\"completion_tokens\":1}}\n\n\
            data: [DONE]\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"late\"}}]}\n";
        let mut events = Vec::new();
        read(body.as_bytes(), |v| {
            events.extend(openai(v)?);
            Ok(true)
        })
        .unwrap();
        assert_eq!(
            events,
            vec![
                Event::Text("hi".into()),
                Event::Truncated,
                Event::Usage {
                    input: Some(5),
                    output: Some(1)
                }
            ]
        );
    }

    #[test]
    fn error_events_fail() {
        assert!(anthropic(&json!({"type":"error","error":{"type":"overloaded_error"}})).is_err());
        assert!(openai(&json!({"error":{"message":"bad"}})).is_err());
    }
}
