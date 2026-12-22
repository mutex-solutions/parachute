//! Error texts for HTTP calls that carry a key. A server may repeat the key in its answer and
//! an HTTP library may print the whole address, so neither is passed on: these texts are made
//! of the status, the kind of failure and words from a fixed list.
use std::error::Error as _;

/// The words of a provider's error that say what to do about it. Only these leave the answer.
const KNOWN: &[&str] = &[
    "invalid_api_key",
    "authentication_error",
    "permission_error",
    "invalid_request_error",
    "not_found_error",
    "model_not_found",
    "model not found",
    "unknown model",
    "does not exist",
    "rate_limit",
    "insufficient_quota",
    "billing",
    "credit",
    "overloaded",
    "context_length_exceeded",
    "request_too_large",
    "content_filter",
    "content policy",
    "safety system",
    "server_error",
    "timeout",
];

/// The [`KNOWN`] words in `answer`, or `otherwise` when it has none.
pub fn known_words(answer: &str, otherwise: &str) -> String {
    let answer = answer.to_lowercase();
    let found: Vec<&str> = KNOWN.iter().copied().filter(|w| answer.contains(w)).collect();
    if found.is_empty() {
        otherwise.to_string()
    } else {
        found.join(", ")
    }
}

/// `HTTP 401: invalid_api_key` for an answer with an error status.
pub fn status(code: u16, answer: &str) -> String {
    let otherwise = if (300..400).contains(&code) {
        "the server sends the call to another address; set that address as the base URL"
    } else {
        "the server gave no known reason"
    };
    format!("HTTP {code}: {}", known_words(answer, otherwise))
}

/// Why no answer came: like the `Display` of [`ureq::Transport`], but without the address (it
/// can hold a password) and without the header that could not be sent (it can be the key).
pub fn transport(e: &ureq::Transport) -> String {
    if e.kind() == ureq::ErrorKind::BadHeader {
        return "a header is not valid: the key may hold a line break or another control character".into();
    }
    let mut out = e.kind().to_string();
    if let Some(m) = e.message() {
        out.push_str(&format!(": {m}"));
    }
    if let Some(s) = e.source() {
        out.push_str(&format!(": {s}"));
    }
    out
}
