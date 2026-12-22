//! Small HTTP helpers shared by the speech backends.

use std::time::Duration;

/// An agent with the timeouts every speech call uses.
pub fn agent(timeout: Duration) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(5))
        .timeout(timeout)
        // ureq would send the speech key along to any host a redirect names.
        .redirects(0)
        .build()
}

/// Join an OpenAI-style base URL and a path under `/v1`. The base may be a bare host
/// (`http://host:8000`), end with `/v1`, or end with a slash.
pub fn v1_url(base: &str, path: &str) -> String {
    let base = base.trim().trim_end_matches('/');
    let base = base.strip_suffix("/v1").unwrap_or(base);
    format!("{base}/v1/{}", path.trim_start_matches('/'))
}

/// True when `url` points at this computer or a private network, so audio sent
/// there does not leave the LAN.
pub fn stays_local(url: &str) -> bool {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    let host = if let Some(v6) = authority.strip_prefix('[') {
        v6.split(']').next().unwrap_or("")
    } else {
        authority.split(':').next().unwrap_or("")
    };
    let host = host.strip_suffix('.').unwrap_or(host).to_ascii_lowercase();
    if host == "localhost" || host.ends_with(".local") {
        return true;
    }
    match host.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(ip)) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
        Ok(std::net::IpAddr::V6(ip)) => {
            ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local()
        }
        Err(_) => false,
    }
}

/// A `multipart/form-data` body.
pub struct Multipart {
    boundary: String,
    body: Vec<u8>,
}

impl Multipart {
    pub fn new() -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        Self {
            boundary: format!("parachute-{nanos:x}"),
            body: Vec::new(),
        }
    }

    pub fn text(mut self, name: &str, value: &str) -> Self {
        self.body.extend_from_slice(
            format!(
                "--{}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n",
                self.boundary
            )
            .as_bytes(),
        );
        self
    }

    pub fn file(mut self, name: &str, filename: &str, mime: &str, data: &[u8]) -> Self {
        self.body.extend_from_slice(
            format!(
                "--{}\r\nContent-Disposition: form-data; name=\"{name}\"; filename=\"{filename}\"\r\nContent-Type: {mime}\r\n\r\n",
                self.boundary
            )
            .as_bytes(),
        );
        self.body.extend_from_slice(data);
        self.body.extend_from_slice(b"\r\n");
        self
    }

    /// (content type, body)
    pub fn finish(mut self) -> (String, Vec<u8>) {
        self.body
            .extend_from_slice(format!("--{}--\r\n", self.boundary).as_bytes());
        (
            format!("multipart/form-data; boundary={}", self.boundary),
            self.body,
        )
    }
}

impl Default for Multipart {
    fn default() -> Self {
        Self::new()
    }
}

/// The answer of a speech call, or one line that says what went wrong. The line never has the
/// server's own words (it may repeat the key), the address (it may hold a password) or a
/// header that could not be sent (it may be the key).
pub fn answer(result: Result<ureq::Response, ureq::Error>) -> anyhow::Result<ureq::Response> {
    match result {
        Ok(r) if r.status() < 300 => Ok(r),
        // A redirect, which [`agent`] does not follow, comes back as `Ok`.
        Ok(r) | Err(ureq::Error::Status(_, r)) => {
            let why = match r.status() {
                300..=399 => "the server sends the call to another address; set that one",
                401 | 403 => "the speech server refused the key",
                402 | 429 => "too many requests, or no credit left",
                404 => "nothing at this address, or an unknown model or voice",
                500.. => "the speech server has a problem",
                _ => "the speech server refused the request",
            };
            anyhow::bail!("HTTP {}: {why}", r.status())
        }
        Err(ureq::Error::Transport(e)) if e.kind() == ureq::ErrorKind::BadHeader => {
            anyhow::bail!("the key holds a line break or another control character")
        }
        Err(ureq::Error::Transport(e)) => {
            let why = std::error::Error::source(&e).map_or(String::new(), |s| format!(": {s}"));
            anyhow::bail!("{}{why}", e.kind())
        }
    }
}

/// Refuse a text-to-speech reply that says it is something else than PCM or WAV: an
/// error message in JSON or an MP3 would be played as noise.
pub fn audio(reply: ureq::Response) -> anyhow::Result<ureq::Response> {
    let kind = reply.content_type().to_ascii_lowercase();
    let pcm = ["wav", "wave", "pcm", "l16", "raw"]
        .iter()
        .any(|k| kind.contains(k));
    let other = kind.starts_with("text/")
        || kind.contains("json")
        || kind.contains("xml")
        || (kind.starts_with("audio/") && !pcm);
    // ureq says text/plain when the header is missing.
    if other && reply.header("content-type").is_some() {
        anyhow::bail!("the speech server sent {kind} instead of PCM or WAV audio");
    }
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls() {
        for base in [
            "http://h:8000",
            "http://h:8000/",
            "http://h:8000/v1",
            "http://h:8000/v1/",
        ] {
            assert_eq!(v1_url(base, "audio/speech"), "http://h:8000/v1/audio/speech");
        }
    }

    #[test]
    fn locality() {
        for u in [
            "http://127.0.0.1:8000",
            "http://localhost/v1",
            "http://192.168.1.20:9000",
            "http://10.1.2.3",
            "http://[::1]:80/x",
            "http://u:p@127.0.0.1",
            "http://[fd00::1]:8000",
            "http://[fe80::1]:8000",
            "http://SPEECH.LOCAL:8000",
            "http://localhost.:8000",
        ] {
            assert!(stays_local(u), "{u}");
        }
        for u in [
            "https://api.elevenlabs.io",
            "https://8.8.8.8",
            "https://example.com:443/v1",
            "https://[2606:4700::1]",
        ] {
            assert!(!stays_local(u), "{u}");
        }
    }

    #[test]
    fn multipart_shape() {
        let (ct, body) = Multipart::new()
            .text("model", "m1")
            .file("file", "a.wav", "audio/wav", b"RIFF")
            .finish();
        let b = String::from_utf8(body).unwrap();
        let boundary = ct.split("boundary=").nth(1).unwrap();
        assert!(b.starts_with(&format!("--{boundary}\r\n")));
        assert!(b.contains("name=\"model\"\r\n\r\nm1\r\n"));
        assert!(b.contains("filename=\"a.wav\"\r\nContent-Type: audio/wav\r\n\r\nRIFF\r\n"));
        assert!(b.ends_with(&format!("--{boundary}--\r\n")));
    }
}
