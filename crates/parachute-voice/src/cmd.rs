//! Speech through a program that is already on the computer.
//!
//! - [`CommandStt`]: one of the dictation tools Omarchy installs, by name (`superwhisper`,
//!   `voxtype`, `hex`; each prints its answer differently, see [`Tool`]), or any command that
//!   takes a WAV file and prints the words. `PARACHUTE_STT=command`, `PARACHUTE_STT_COMMAND`.
//! - [`CommandTts`]: `spd-say`, or any command that gets the text on stdin and writes audio
//!   (WAV, or raw 16-bit mono PCM) to stdout, such as `espeak-ng --stdin --stdout`.
//!   `PARACHUTE_TTS=command`, `PARACHUTE_TTS_COMMAND`.
//!
//! Commands run through `sh -c`, so pipes work. `{file}` and `{text}` are replaced by the
//! shell-quoted value; a speech-to-text command without `{file}` gets the path appended.

use crate::pcm;
use crate::stt::Stt;
use crate::tts::{Sink, Tts, stream_pcm};
use anyhow::{Context, Result, bail};
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Quote `s` for `sh`: wrapped in single quotes, with every `'` written as `'\''`.
pub fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// A directory only this user can read, for the recording handed to the command.
fn private_dir() -> PathBuf {
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .unwrap_or_else(std::env::temp_dir);
    base.join("parachute")
}

/// Read a pipe to its end on its own thread.
fn drain(pipe: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut out = Vec::new();
        if let Some(mut pipe) = pipe {
            let _ = pipe.read_to_end(&mut out);
        }
        String::from_utf8_lossy(&out).into_owned()
    })
}

/// Kills the child when dropped, so a stopped answer does not keep talking.
struct Reap(Child);

impl Drop for Reap {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// How a speech-to-text command answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    /// `superwhisper transcribe FILE` only starts the work and prints a session id; the text
    /// is in `superwhisper status` once that session is the last one.
    Superwhisper,
    /// `voxtype transcribe FILE` prints progress lines, an empty line, then the text.
    Voxtype,
    /// `hex transcribe FILE` prints the text.
    Hex,
    /// Any other command: what it prints is the text.
    Other,
}

impl Tool {
    /// The tool a configured command names. Only the bare name selects a known tool, so a
    /// command written out in full is run as it is.
    pub fn of(command: &str) -> Self {
        match command.trim() {
            "superwhisper" => Self::Superwhisper,
            "voxtype" => Self::Voxtype,
            "hex" => Self::Hex,
            _ => Self::Other,
        }
    }
}

/// The transcript in what `voxtype transcribe` prints: everything after the first empty
/// line (none when it heard no speech).
fn voxtype_text(out: &str) -> String {
    let text = out.split_once("\n\n").map_or("", |(_, t)| t);
    words(text)
}

/// The answer for `session` in the JSON of `superwhisper status`: `None` while it works.
fn superwhisper_text(status: &serde_json::Value, session: u64) -> Option<Result<String>> {
    let last = status.get("last").filter(|l| !l.is_null())?;
    if last.get("session_id").and_then(serde_json::Value::as_u64) != Some(session) {
        return None;
    }
    if let Some(e) = last
        .get("error")
        .and_then(|e| e.as_str())
        .filter(|e| !e.is_empty())
    {
        return Some(Err(anyhow::anyhow!("Superwhisper: {e}")));
    }
    let text = ["prepared", "raw"]
        .iter()
        .find_map(|k| last.get(k).and_then(|t| t.as_str()).filter(|t| !t.is_empty()));
    Some(Ok(words(text.unwrap_or(""))))
}

/// `s` on one line with single spaces.
fn words(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Speech to text by running a command on a WAV file.
pub struct CommandStt {
    /// A known tool's name ([`Tool`]) or a command line, e.g. `mytool --wav {file}`.
    pub command: String,
    /// Give up after this long.
    pub timeout: Duration,
}

impl CommandStt {
    pub fn new(command: &str) -> Self {
        Self {
            command: command.trim().to_string(),
            timeout: Duration::from_secs(60),
        }
    }

    /// The shell line for a recording at `file`.
    pub fn line(&self, file: &str) -> String {
        let quoted = sh_quote(file);
        if Tool::of(&self.command) != Tool::Other {
            return format!("{} transcribe {quoted}", self.command);
        }
        if self.command.contains("{file}") {
            self.command.replace("{file}", &quoted)
        } else {
            format!("{} {quoted}", self.command)
        }
    }
}

impl Stt for CommandStt {
    fn name(&self) -> &str {
        "command"
    }

    /// Unknown: a dictation tool may use its own cloud. Treated as not local, so audio is
    /// never sent speculatively.
    fn stays_local(&self) -> bool {
        false
    }

    fn transcribe(&self, samples: &[i16], rate: u32) -> Result<String> {
        let dir = private_dir();
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)
            .with_context(|| format!("cannot create {}", dir.display()))?;
        // Several recordings can be with the tool at once.
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let file = dir.join(format!("say-{}-{n}.wav", std::process::id()));
        std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&file)
            .and_then(|mut f| f.write_all(&pcm::wav_bytes(samples, rate)))
            .with_context(|| format!("cannot write {}", file.display()))?;
        let line = self.line(&file.to_string_lossy());
        let result = match Tool::of(&self.command) {
            Tool::Superwhisper => self.superwhisper(&line),
            Tool::Voxtype => self.run(&line).map(|o| voxtype_text(&o)),
            Tool::Hex | Tool::Other => self.run(&line).map(|o| words(&o)),
        };
        let _ = std::fs::remove_file(&file);
        result
    }
}

impl CommandStt {
    /// Hand the file to the running Superwhisper and wait for that session's text.
    fn superwhisper(&self, line: &str) -> Result<String> {
        let json = |text: &str| -> Result<serde_json::Value> {
            serde_json::from_str(text.trim()).context("Superwhisper gave an answer I cannot read")
        };
        let start = Instant::now();
        let session = json(&self.run(line)?)?
            .get("session_id")
            .and_then(serde_json::Value::as_u64)
            .context("Superwhisper did not start. Open Superwhisper once and try again")?;
        while start.elapsed() < self.timeout {
            if let Some(answer) = superwhisper_text(&json(&self.run("superwhisper status")?)?, session) {
                return answer;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        bail!("Superwhisper gave no answer in {} s", self.timeout.as_secs())
    }

    /// Run a shell line and return what it printed.
    fn run(&self, line: &str) -> Result<String> {
        let child = Command::new("sh")
            .arg("-c")
            .arg(line)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("cannot start the speech-to-text command")?;
        let mut child = Reap(child);
        // Read while it runs: a long answer or a long log would fill its pipe and stall it.
        let reader = drain(child.0.stdout.take());
        let log = drain(child.0.stderr.take());
        let start = Instant::now();
        loop {
            if child.0.try_wait()?.is_some() {
                break;
            }
            if start.elapsed() > self.timeout {
                bail!(
                    "the speech-to-text command gave no answer in {} s",
                    self.timeout.as_secs()
                );
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let status = child.0.wait()?;
        if !status.success() {
            let err = log.join().unwrap_or_default();
            let why = err.lines().last().unwrap_or("").trim().to_string();
            bail!("the speech-to-text command failed ({status}): {why}");
        }
        Ok(reader.join().unwrap_or_default())
    }
}

/// Text to speech by running a command.
pub struct CommandTts {
    /// `spd-say`, or a command line, e.g. `espeak-ng --stdin --stdout`.
    pub command: String,
    /// The rate of raw PCM on the command's stdout (a WAV header overrides it).
    pub pcm_rate: u32,
}

impl CommandTts {
    pub fn new(command: &str, pcm_rate: u32) -> Self {
        Self {
            command: command.trim().to_string(),
            pcm_rate,
        }
    }
}

impl Tts for CommandTts {
    fn name(&self) -> &str {
        "command"
    }

    fn id(&self) -> String {
        format!("command|{}|{}", self.command, self.pcm_rate)
    }

    fn speak(&self, text: &str, out: Sink) -> Result<()> {
        if self.command == "spd-say" {
            return spd_say(text, self.pcm_rate, out);
        }
        let line = self.command.replace("{text}", &sh_quote(text));
        let child = Command::new("sh")
            .arg("-c")
            .arg(line)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("cannot start the text-to-speech command")?;
        let mut child = Reap(child);
        if let Some(mut stdin) = child.0.stdin.take() {
            // A command that takes the text as an argument may not read stdin at all.
            let _ = stdin.write_all(text.as_bytes());
            let _ = stdin.write_all(b"\n");
        }
        let stdout = child.0.stdout.take().context("no output from the command")?;
        // Returning early (the sink said stop) kills the command.
        stream_pcm(stdout, self.pcm_rate, out)
    }

    /// There is no server to warm up, and an unknown command may use one elsewhere.
    fn stays_local(&self) -> bool {
        false
    }
}

/// Speak through Speech Dispatcher, which plays the sound itself. The sink gets empty
/// chunks: they mark the phrase as being spoken and tell when to stop.
fn spd_say(text: &str, rate: u32, out: Sink) -> Result<()> {
    let child = Command::new("spd-say")
        .args(["-w", "--", text])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("cannot start spd-say")?;
    let mut child = Reap(child);
    loop {
        if let Some(status) = child.0.try_wait()? {
            if !status.success() {
                bail!("spd-say failed ({status})");
            }
            return Ok(());
        }
        if !out(rate, &[]) {
            let _ = Command::new("spd-say").arg("-S").status();
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(40));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting() {
        assert_eq!(sh_quote("a b"), "'a b'");
        assert_eq!(sh_quote("it's"), "'it'\\''s'");
        let s = CommandStt::new("tool transcribe {file} --plain");
        assert_eq!(s.line("/x y.wav"), "tool transcribe '/x y.wav' --plain");
        assert_eq!(CommandStt::new("tool").line("/a.wav"), "tool '/a.wav'");
    }

    #[test]
    fn transcribes_with_a_command() {
        // The "tool" checks it got a WAV file and prints words on two lines.
        let s = CommandStt::new("head -c 4 {file}; printf '\\n open   the\\nfiles \\n'");
        assert_eq!(s.transcribe(&[0; 160], 16000).unwrap(), "RIFF open the files");
        let err = CommandStt::new("sh -c 'echo broken >&2; exit 3' #")
            .transcribe(&[0; 16], 16000)
            .unwrap_err();
        assert!(format!("{err:#}").contains("broken"), "{err:#}");
        // A tool that logs more than a pipe holds must not stall.
        let noisy = CommandStt::new("head -c 300000 /dev/zero >&2; echo done #");
        assert_eq!(noisy.transcribe(&[0; 16], 16000).unwrap(), "done");
        let mut slow = CommandStt::new("sleep 5 #");
        slow.timeout = Duration::from_millis(100);
        assert!(slow.transcribe(&[0; 16], 16000).is_err());
    }

    #[test]
    fn speaks_with_a_command() {
        // Raw PCM on stdout: 100 samples from /dev/zero at the given rate.
        let t = CommandTts::new("cat >/dev/null; head -c 200 /dev/zero", 22050);
        let mut n = 0;
        t.speak("hello", &mut |rate, s| {
            assert_eq!(rate, 22050);
            n += s.len();
            true
        })
        .unwrap();
        assert_eq!(n, 100);
        // The text can also go into the command line, quoted for the shell.
        let t = CommandTts::new("test {text} = 'it'\\''s ok' && head -c 20 /dev/zero", 24000);
        let mut n = 0;
        t.speak("it's ok", &mut |_, s| {
            n += s.len();
            true
        })
        .unwrap();
        assert_eq!(n, 10);
    }

    #[test]
    fn known_tools_are_called_their_own_way() {
        assert_eq!(
            CommandStt::new("voxtype").line("/a.wav"),
            "voxtype transcribe '/a.wav'"
        );
        assert_eq!(Tool::of(" hex "), Tool::Hex);
        assert_eq!(Tool::of("hex transcribe {file}"), Tool::Other);
        // What voxtype 1.3 prints.
        let out = "Loading audio file: \"/a.wav\"\nAudio format: 16000 Hz, 1 channel(s), Int\n\
                   Processing 24000 samples (1.50s)...\n\nIs Wi-Fi turned on?\n";
        assert_eq!(voxtype_text(out), "Is Wi-Fi turned on?");
        assert_eq!(
            voxtype_text("Loading\nNo speech detected, skipping transcription.\n"),
            ""
        );
    }

    #[test]
    fn superwhisper_answers_are_matched_by_session() {
        // Trimmed from the real `superwhisper status` (1.4.1).
        let done = serde_json::json!({"phase": "idle", "last": {
            "session_id": 2, "prepared": "Is Wi-Fi turned on?", "raw": "is wifi turned on"}});
        let text = |v: &serde_json::Value, id| superwhisper_text(v, id).map(|r| r.unwrap());
        assert_eq!(text(&done, 2).as_deref(), Some("Is Wi-Fi turned on?"));
        assert_eq!(text(&done, 3), None);
        assert_eq!(
            text(&serde_json::json!({"phase": "transcribing", "last": null}), 2),
            None
        );
        let bad = serde_json::json!({"last": {"session_id": 2, "error": "no model"}});
        assert!(superwhisper_text(&bad, 2).unwrap().is_err());
    }
}
