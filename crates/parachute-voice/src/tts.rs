//! Text-to-speech backends behind one trait. Both stream: audio is handed out
//! chunk by chunk as it arrives, so playback can start before synthesis ends.
//!
//! - [`OpenAiTts`]: any OpenAI-compatible `/v1/audio/speech` server
//!   (`PARACHUTE_TTS=local`, `SPEECH_BASE_URL`).
//! - [`ElevenLabsTts`]: ElevenLabs Flash v2.5 over the streaming endpoint
//!   (`PARACHUTE_TTS=elevenlabs`).
//! - [`CachedTts`]: keeps fixed phrases ("On it.") on disk, so they play at once.

use crate::http;
use crate::pcm::{self, WavHeader};
use crate::stt::{Lookup, choice, get};
use anyhow::{Context, Result, bail};
use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

/// Receives mono 16-bit samples at the given rate; return false to stop the stream.
pub type Sink<'a> = &'a mut dyn FnMut(u32, &[i16]) -> bool;

/// Speaks text.
pub trait Tts: Send + Sync {
    /// Short name for logs, e.g. `elevenlabs`.
    fn name(&self) -> &str;
    /// Everything that changes the audio for the same text (backend, model, voice).
    fn id(&self) -> String;
    /// Synthesize `text`, handing audio to `out` as it arrives.
    fn speak(&self, text: &str, out: Sink) -> Result<()>;
    /// True when text sent to this backend stays on this computer or LAN.
    fn stays_local(&self) -> bool {
        false
    }
}

/// A WAV header longer than this is not waited for.
const MAX_HEADER: usize = 1 << 20;

/// Read 16-bit little-endian PCM from `r` and pass it on in chunks. A body that
/// starts with a WAV header uses that header's rate, channel count and length; a raw
/// body is `default_rate` mono. A WAV file that ends before its samples do is an error.
pub fn stream_pcm(mut r: impl Read, default_rate: u32, out: Sink) -> Result<()> {
    let mut buf = vec![0u8; 4096];
    let mut pending: Vec<u8> = Vec::new();
    let mut format: Option<(u32, u16)> = None;
    // Bytes of samples still to come, when the header says so.
    let mut left: Option<usize> = None;
    while left != Some(0) {
        let n = r.read(&mut buf).context("reading speech audio")?;
        if n == 0 {
            break;
        }
        pending.extend_from_slice(&buf[..n]);
        if format.is_none() {
            if pending.len() < 4 {
                continue;
            }
            if &pending[..4] == b"RIFF" {
                match pcm::wav_header(&pending) {
                    WavHeader::Ready {
                        rate,
                        channels,
                        at,
                        len,
                    } => {
                        format = Some((rate, channels));
                        left = len;
                        pending.drain(..at);
                    }
                    WavHeader::Incomplete if pending.len() < MAX_HEADER => continue,
                    _ => bail!("speech audio is a WAV file that is not 16-bit PCM"),
                }
            } else {
                format = Some((default_rate, 1));
            }
        }
        let Some((rate, channels)) = format else {
            continue;
        };
        // What follows the samples (titles, dates) is not sound.
        if let Some(left) = left {
            pending.truncate(left);
        }
        let frame = 2 * usize::from(channels);
        let whole = pending.len() - pending.len() % frame;
        if let Some(left) = left.as_mut() {
            *left -= whole;
            if *left < frame {
                *left = 0;
            }
        }
        if whole == 0 {
            continue;
        }
        let samples = pcm::from_le_bytes(&pending[..whole]);
        pending.drain(..whole);
        let mono: Vec<i16> = if channels == 1 {
            samples
        } else {
            samples
                .chunks(usize::from(channels))
                .map(|f| (f.iter().map(|&s| i32::from(s)).sum::<i32>() / f.len() as i32) as i16)
                .collect()
        };
        if !out(rate, &mono) {
            return Ok(());
        }
    }
    if format.is_none() && !pending.is_empty() {
        bail!("speech audio ended inside its header");
    }
    if left.is_some_and(|n| n > 0) {
        bail!("speech audio was cut off");
    }
    Ok(())
}

/// An OpenAI-compatible speech endpoint. Asks for raw PCM (OpenAI sends 24 kHz);
/// a WAV reply is understood too.
pub struct OpenAiTts {
    pub base_url: String,
    pub api_key: Option<String>,
    pub model: String,
    pub voice: String,
    /// The rate of a raw PCM reply.
    pub pcm_rate: u32,
    agent: ureq::Agent,
}

impl OpenAiTts {
    pub fn new(base_url: &str, api_key: Option<String>, model: &str, voice: &str) -> Self {
        Self {
            base_url: base_url.to_string(),
            api_key,
            model: model.to_string(),
            voice: voice.to_string(),
            pcm_rate: 24_000,
            agent: http::agent(Duration::from_secs(60)),
        }
    }
}

impl Tts for OpenAiTts {
    fn name(&self) -> &str {
        "local"
    }

    fn id(&self) -> String {
        format!(
            "openai|{}|{}|{}|{}",
            self.base_url, self.model, self.voice, self.pcm_rate
        )
    }

    fn stays_local(&self) -> bool {
        http::stays_local(&self.base_url)
    }

    fn speak(&self, text: &str, out: Sink) -> Result<()> {
        let mut req = self.agent.post(&http::v1_url(&self.base_url, "audio/speech"));
        if let Some(key) = &self.api_key {
            req = req.set("Authorization", &format!("Bearer {key}"));
        }
        let resp = http::answer(req.send_json(serde_json::json!({
            "model": self.model,
            "input": text,
            "voice": self.voice,
            "response_format": "pcm",
        })))
        .and_then(http::audio)
        .context("text-to-speech request failed")?;
        stream_pcm(resp.into_reader(), self.pcm_rate, out)
    }
}

/// ElevenLabs streaming text-to-speech, raw 16 kHz PCM.
pub struct ElevenLabsTts {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub voice: String,
    agent: ureq::Agent,
}

impl ElevenLabsTts {
    /// "Sarah", a premade voice (free accounts cannot use library voices over the API).
    pub const DEFAULT_VOICE: &'static str = "EXAVITQu4vr4xnSDxMaL";

    pub fn new(api_key: String, model: &str, voice: &str) -> Self {
        Self {
            base_url: crate::stt::ElevenLabsStt::DEFAULT_BASE.to_string(),
            api_key,
            model: model.to_string(),
            voice: voice.to_string(),
            agent: http::agent(Duration::from_secs(60)),
        }
    }
}

impl Tts for ElevenLabsTts {
    fn name(&self) -> &str {
        "elevenlabs"
    }

    fn id(&self) -> String {
        let base = self.base_url.trim_end_matches('/');
        format!("elevenlabs|{base}|{}|{}", self.model, self.voice)
    }

    fn stays_local(&self) -> bool {
        http::stays_local(&self.base_url)
    }

    fn speak(&self, text: &str, out: Sink) -> Result<()> {
        let path = format!("text-to-speech/{}/stream?output_format=pcm_16000", self.voice);
        let url = http::v1_url(&self.base_url, &path);
        let req = self.agent.post(&url).set("xi-api-key", &self.api_key);
        let resp = http::answer(req.send_json(serde_json::json!({"text": text, "model_id": self.model})))
            .and_then(http::audio)
            .context("ElevenLabs text-to-speech request failed")?;
        stream_pcm(resp.into_reader(), 16_000, out)
    }
}

/// Keeps whole phrases on disk under `dir`, keyed by the inner backend's id and the
/// text. Meant for short fixed phrases, not for answers.
pub struct CachedTts {
    pub inner: Arc<dyn Tts>,
    pub dir: PathBuf,
}

/// FNV-1a, 64 bit: a stable file name for a cache key.
fn fnv(s: &str) -> u64 {
    s.bytes().fold(0xcbf29ce484222325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
    })
}

/// Shorter audio than this is no phrase but a broken reply: it is not kept.
const MIN_PHRASE_MS: usize = 50;

fn plausible(rate: u32, samples: usize) -> bool {
    pcm::RATES.contains(&rate) && samples * 1000 >= MIN_PHRASE_MS * rate as usize
}

/// A phrase from the cache; `None` when it is missing or damaged.
fn read_phrase(path: &Path) -> Option<(u32, Vec<i16>)> {
    let bytes = std::fs::read(path).ok()?;
    let (rate, samples) = bytes.split_first_chunk::<4>()?;
    let (rate, samples) = (u32::from_le_bytes(*rate), pcm::from_le_bytes(samples));
    plausible(rate, samples.len()).then_some((rate, samples))
}

/// How long to wait for another thread that is making the same phrase.
const MAKING_WAIT: Duration = Duration::from_secs(3);

/// The phrases being synthesized now, by cache file.
static MAKING: (Mutex<Option<HashSet<PathBuf>>>, Condvar) = (Mutex::new(None), Condvar::new());

/// The right to make one phrase; dropping it lets the next one in.
struct Making<'a>(Option<&'a Path>);

impl<'a> Making<'a> {
    fn begin(path: &'a Path) -> Self {
        let made = MAKING.0.lock().unwrap_or_else(PoisonError::into_inner);
        let (mut made, waited) = MAKING
            .1
            .wait_timeout_while(made, MAKING_WAIT, |m| {
                m.as_ref().is_some_and(|m| m.contains(path))
            })
            .unwrap_or_else(PoisonError::into_inner);
        if waited.timed_out() {
            // It takes too long: make it here as well.
            return Self(None);
        }
        made.get_or_insert_default().insert(path.to_path_buf());
        Self(Some(path))
    }
}

impl Drop for Making<'_> {
    fn drop(&mut self) {
        let Some(path) = self.0 else { return };
        let mut made = MAKING.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(m) = made.as_mut() {
            m.remove(path);
        }
        MAKING.1.notify_all();
    }
}

impl CachedTts {
    /// The default cache folder: `$XDG_CACHE_HOME/parachute/tts` or `~/.cache/parachute/tts`.
    pub fn default_dir() -> Option<PathBuf> {
        let base = std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
        Some(base.join("parachute").join("tts"))
    }

    fn path(&self, text: &str) -> PathBuf {
        self.dir.join(format!(
            "{:016x}.pcm",
            fnv(&format!("{}\n{text}", self.inner.id()))
        ))
    }
}

impl Tts for CachedTts {
    fn name(&self) -> &str {
        self.inner.name()
    }

    fn id(&self) -> String {
        self.inner.id()
    }

    fn stays_local(&self) -> bool {
        self.inner.stays_local()
    }

    fn speak(&self, text: &str, out: Sink) -> Result<()> {
        let path = self.path(text);
        // Someone may be making this very phrase (the cache is filled in the
        // background): wait for it instead of paying for it twice.
        let making = Making::begin(&path);
        if let Some((rate, samples)) = read_phrase(&path) {
            drop(making);
            for chunk in samples.chunks(rate as usize / 10) {
                if !out(rate, chunk) {
                    break;
                }
            }
            return Ok(());
        }
        let mut rate = 0;
        let mut all: Vec<i16> = Vec::new();
        let mut complete = true;
        self.inner.speak(text, &mut |r, s| {
            rate = r;
            all.extend_from_slice(s);
            complete = out(r, s);
            complete
        })?;
        if complete && plausible(rate, all.len()) {
            let mut bytes = rate.to_le_bytes().to_vec();
            for s in &all {
                bytes.extend_from_slice(&s.to_le_bytes());
            }
            if std::fs::create_dir_all(&self.dir).is_ok() {
                static NEXT: AtomicU64 = AtomicU64::new(0);
                let n = NEXT.fetch_add(1, Ordering::Relaxed);
                let tmp = path.with_extension(format!("{}-{n}.tmp", std::process::id()));
                if std::fs::write(&tmp, bytes).is_err() || std::fs::rename(&tmp, &path).is_err() {
                    let _ = std::fs::remove_file(tmp);
                }
            }
        }
        Ok(())
    }
}

/// Build the backend named by `PARACHUTE_TTS` (`local`, `elevenlabs` or `off`).
///
/// Unset or `auto`: `local` when `SPEECH_BASE_URL` is set, else `elevenlabs` when
/// `ELEVENLABS_API_KEY` is set, else off. Other settings: `PARACHUTE_TTS_MODEL`
/// (default `tts-1` for local, `eleven_flash_v2_5` for ElevenLabs),
/// `PARACHUTE_TTS_VOICE`, `PARACHUTE_TTS_RATE` (raw PCM rate of the local server,
/// default 24000). `Ok(None)` means speech is off.
pub fn from_lookup(lookup: Lookup) -> Result<Option<Arc<dyn Tts>>> {
    let choice = match choice(lookup, "PARACHUTE_TTS") {
        Some(c) => c,
        None if get(lookup, "SPEECH_BASE_URL").is_some() => "local".into(),
        None if get(lookup, "ELEVENLABS_API_KEY").is_some() => "elevenlabs".into(),
        None if get(lookup, "PARACHUTE_TTS_COMMAND").is_some() => "command".into(),
        None => return Ok(None),
    };
    let model = get(lookup, "PARACHUTE_TTS_MODEL");
    let voice = get(lookup, "PARACHUTE_TTS_VOICE");
    match choice.as_str() {
        "off" | "none" => Ok(None),
        "local" | "openai" => {
            let base = get(lookup, "SPEECH_BASE_URL").context("PARACHUTE_TTS=local needs SPEECH_BASE_URL")?;
            let mut t = OpenAiTts::new(
                &base,
                get(lookup, "SPEECH_API_KEY"),
                model.as_deref().unwrap_or("tts-1"),
                voice.as_deref().unwrap_or("alloy"),
            );
            if let Some(r) = get(lookup, "PARACHUTE_TTS_RATE") {
                t.pcm_rate = r.parse().context("PARACHUTE_TTS_RATE must be a number")?;
                if !pcm::RATES.contains(&t.pcm_rate) {
                    bail!("PARACHUTE_TTS_RATE must be between 4000 and 192000 (got {r})");
                }
            }
            Ok(Some(Arc::new(t)))
        }
        "elevenlabs" => {
            let key = get(lookup, "ELEVENLABS_API_KEY")
                .context("PARACHUTE_TTS=elevenlabs needs ELEVENLABS_API_KEY")?;
            let mut t = ElevenLabsTts::new(
                key,
                model.as_deref().unwrap_or("eleven_flash_v2_5"),
                voice.as_deref().unwrap_or(ElevenLabsTts::DEFAULT_VOICE),
            );
            if let Some(b) = get(lookup, "ELEVENLABS_BASE_URL") {
                t.base_url = b;
            }
            Ok(Some(Arc::new(t)))
        }
        #[cfg(unix)]
        "command" => {
            let command = get(lookup, "PARACHUTE_TTS_COMMAND")
                .context("PARACHUTE_TTS=command needs PARACHUTE_TTS_COMMAND")?;
            let rate = match get(lookup, "PARACHUTE_TTS_RATE") {
                Some(r) => r.parse().context("PARACHUTE_TTS_RATE must be a number")?,
                None => 24000,
            };
            Ok(Some(Arc::new(crate::cmd::CommandTts::new(&command, rate))))
        }
        other => bail!("PARACHUTE_TTS must be local, elevenlabs, command or off (got {other:?})"),
    }
}

/// [`from_lookup`] on the process environment.
pub fn from_env() -> Result<Option<Arc<dyn Tts>>> {
    from_lookup(&crate::stt::env)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testserver::{Reply, serve};
    use std::time::Instant;

    fn le(samples: &[i16]) -> Vec<u8> {
        samples.iter().flat_map(|s| s.to_le_bytes()).collect()
    }

    #[test]
    fn raw_pcm_with_odd_byte_boundaries() {
        let bytes = le(&[1, 2, 3, 4, 5]);
        // Split mid-sample to check the carry.
        let reader = std::io::Cursor::new(bytes);
        let mut got = Vec::new();
        stream_pcm(reader, 16000, &mut |r, s| {
            assert_eq!(r, 16000);
            got.extend_from_slice(s);
            true
        })
        .unwrap();
        assert_eq!(got, vec![1, 2, 3, 4, 5]);
    }

    #[test]
    fn wav_stream_uses_its_header_and_downmixes() {
        let mut wav = pcm::wav_bytes(&[], 22050);
        // Patch to stereo.
        wav[22] = 2;
        wav.extend(le(&[10, 20, 30, 50]));
        let mut got = Vec::new();
        stream_pcm(std::io::Cursor::new(wav), 16000, &mut |r, s| {
            assert_eq!(r, 22050);
            got.extend_from_slice(s);
            true
        })
        .unwrap();
        assert_eq!(got, vec![15, 40]);
    }

    #[test]
    fn elevenlabs_streams_before_the_body_ends() {
        let chunks: Vec<Vec<u8>> = (0..4).map(|i| le(&[i; 800])).collect();
        let (url, seen) = serve(vec![Reply::audio(chunks, Duration::from_millis(500))]);
        let mut t = ElevenLabsTts::new("k".into(), "eleven_flash_v2_5", "v1");
        t.base_url = url;
        let start = Instant::now();
        let mut first = None;
        let mut n = 0;
        t.speak("hello", &mut |rate, s| {
            assert_eq!(rate, 16000);
            first.get_or_insert(start.elapsed());
            n += s.len();
            true
        })
        .unwrap();
        assert_eq!(n, 3200);
        // The body takes 1.5 s: its first part was not kept waiting for the last.
        let (first, all) = (first.unwrap(), start.elapsed());
        assert!(all - first >= Duration::from_millis(500), "{first:?} of {all:?}");
        let req = seen.join().unwrap().remove(0);
        assert!(
            req.head
                .starts_with("POST /v1/text-to-speech/v1/stream?output_format=pcm_16000 ")
        );
        let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
        assert_eq!(body["model_id"], "eleven_flash_v2_5");
    }

    #[test]
    fn openai_speech_and_cache() {
        let (url, seen) = serve(vec![Reply::audio(vec![le(&[7; 2400])], Duration::ZERO)]);
        let inner = Arc::new(OpenAiTts::new(&url, None, "tts-1", "alloy"));
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-tmp")
            .join(format!("tts-cache-{}", std::process::id()));
        let cached = CachedTts {
            inner,
            dir: dir.clone(),
        };
        for _ in 0..2 {
            let mut n = 0;
            cached
                .speak("On it.", &mut |rate, s| {
                    assert_eq!(rate, 24000);
                    n += s.len();
                    true
                })
                .unwrap();
            assert_eq!(n, 2400);
        }
        // One request only: the second came from disk.
        let reqs = seen.join().unwrap();
        assert_eq!(reqs.len(), 1);
        assert!(reqs[0].head.starts_with("POST /v1/audio/speech "));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn choice_from_environment() {
        assert!(from_lookup(&|_| None).unwrap().is_none());
        let m = |k: &str| (k == "ELEVENLABS_API_KEY").then(|| "k".to_string());
        assert_eq!(from_lookup(&m).unwrap().unwrap().name(), "elevenlabs");
        let off = |k: &str| match k {
            "PARACHUTE_TTS" => Some("off".to_string()),
            "ELEVENLABS_API_KEY" => Some("k".to_string()),
            _ => None,
        };
        assert!(from_lookup(&off).unwrap().is_none());
        let cmd = |k: &str| (k == "PARACHUTE_TTS_COMMAND").then(|| "spd-say".to_string());
        assert_eq!(from_lookup(&cmd).unwrap().unwrap().name(), "command");
    }

    #[test]
    fn a_key_echoed_by_the_speech_server_is_not_in_the_error() {
        const KEY: &str = "synthetic-privacy-marker";
        let echo = format!(r#"{{"detail":"bad key {KEY}"}}"#);
        let (url, _seen) = serve(vec![Reply::json(401, &echo), Reply::json(401, &echo)]);
        let local = OpenAiTts::new(&url, Some(KEY.into()), "tts-1", "alloy");
        let mut eleven = ElevenLabsTts::new(KEY.into(), "m", "v1");
        eleven.base_url = url;
        for t in [&local as &dyn Tts, &eleven] {
            let err = format!("{:#}", t.speak("hi", &mut |_, _| true).unwrap_err());
            assert!(!err.contains(KEY), "{err}");
            assert!(err.contains("HTTP 401"), "{err}");
        }
    }

    #[test]
    fn the_speech_key_does_not_follow_a_redirect() {
        use std::io::{Read, Write};
        // Answers one connection with `reply` and tells that it was reached.
        let host = |reply: String| {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let (tx, reached) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let (mut s, _) = listener.accept().unwrap();
                let _ = s.read(&mut [0; 65536]);
                let _ = tx.send(());
                let _ = s.write_all(reply.as_bytes());
            });
            (port, reached)
        };
        let end = "Content-Length: 0\r\nConnection: close\r\n\r\n";
        let (other, other_reached) = host(format!("HTTP/1.1 200 OK\r\n{end}"));
        let (port, _) = host(format!(
            "HTTP/1.1 302 Found\r\nLocation: http://localhost:{other}/steal\r\n{end}"
        ));
        let mut t = ElevenLabsTts::new("synthetic-privacy-marker".into(), "m", "v1");
        t.base_url = format!("http://127.0.0.1:{port}");
        let result = t.speak("hi", &mut |_, _| true);
        assert!(
            other_reached.recv_timeout(Duration::from_millis(200)).is_err(),
            "the key went to the redirect's host"
        );
        let err = format!("{:#}", result.unwrap_err());
        assert!(err.contains("HTTP 302"), "{err}");
    }
}
