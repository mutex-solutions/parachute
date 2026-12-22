//! `parachute listen`: press a key, speak, Parachute does the task and answers aloud.
//!
//! Capture (mic or WAV) -> endpoint -> transcript -> the same agent loop as
//! `parachute run` -> a short spoken acknowledgement at once and the result at the end.
//! A second invocation while one is recording stops the recording (toggle); `--stop`
//! does the same for the release of a push-to-talk key.

use anyhow::{Context, Result};
use parachute_voice::control::{self, Claim, Phase};
use parachute_voice::early::EarlyMode;
use parachute_voice::hear::{self, Ended, HearOptions, Heard};
use parachute_voice::speaker::Speaker;
use parachute_voice::tts::{CachedTts, Sink, Tts};
use parachute_voice::{device, pcm, stt, tts, utterance};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

/// Spoken as soon as the request is understood; cached on disk, so it plays at once.
const ACK: &str = "On it.";
const STOPPED: &str = "Okay.";
const MISSED: &str = "Sorry, I didn't catch that.";

/// Options of `parachute listen`.
pub struct ListenArgs {
    pub once: bool,
    pub audio: Option<PathBuf>,
    pub play_audio: bool,
    pub hold: bool,
    pub stop: bool,
    pub mic: Option<String>,
    pub list_mics: bool,
    pub quiet: bool,
    pub model: Option<String>,
    pub yes: bool,
    pub max_turns: u32,
    pub verbose: bool,
    pub json: bool,
    pub save_audio: Option<PathBuf>,
}

/// Plays fixed samples: lets a WAV file go through a [`Speaker`].
struct Clip(Vec<i16>);

impl Tts for Clip {
    fn name(&self) -> &str {
        "clip"
    }
    fn id(&self) -> String {
        "clip".into()
    }
    fn speak(&self, _text: &str, out: Sink) -> Result<()> {
        for c in self.0.chunks(1600) {
            if !out(pcm::RATE, c) {
                break;
            }
        }
        Ok(())
    }
}

/// Run `parachute listen`. Returns the process exit code.
pub fn run(a: ListenArgs) -> Result<i32> {
    let path = control::socket_path()?;
    if a.stop {
        match control::send(&path, "stop")? {
            Some(reply) => eprintln!("parachute listen: {reply}"),
            None => eprintln!("parachute listen: not running"),
        }
        return Ok(0);
    }
    if a.list_mics {
        for n in device::input_names()? {
            println!("{n}");
        }
        return Ok(0);
    }
    // Claim the socket first: a quick tap of a push-to-talk key must find us.
    let ctl = match control::claim(&path, "toggle")? {
        Claim::Owner(c) => c,
        Claim::Sent(reply) => {
            eprintln!("parachute listen: {reply}");
            return Ok(0);
        }
    };
    ctl.set(Phase::Listening);
    // Start capturing before anything slow, so the first words are not lost.
    let mut source = Source::open(&a)?;

    let stt = stt::from_env()?;
    let early = EarlyMode::parse(std::env::var("PARACHUTE_STT_EARLY").ok().as_deref())?;
    let voice = if a.quiet { None } else { tts::from_env()? };
    let speaker = voice.as_ref().map(|_| Speaker::spawn(device::speaker_output()));
    let ack: Option<Arc<dyn Tts>> = voice.as_ref().map(|v| {
        let dir = CachedTts::default_dir().unwrap_or_else(|| PathBuf::from(".parachute-tts"));
        Arc::new(CachedTts {
            inner: v.clone(),
            dir,
        }) as Arc<dyn Tts>
    });
    // Fill the phrase cache in the background on first use.
    if let Some(ack) = ack.clone() {
        std::thread::spawn(move || {
            for p in [ACK, STOPPED, MISSED] {
                let _ = ack.speak(p, &mut |_, _| true);
            }
        });
    }
    warm_local(&stt, voice.as_ref());
    let opts = HearOptions {
        vad_end: !a.hold,
        early,
        ..HearOptions::default()
    };
    let mut platform = parachute_linux::LinuxBackend::new(None)?;
    platform.on_effect = crate::ui::effect_hook();
    eprintln!(
        "parachute listen: {} (stt {}, early {}, tts {}){}",
        source.describe(),
        stt.name(),
        if early.enabled_for(stt.as_ref()) {
            "on"
        } else {
            "off"
        },
        voice.as_ref().map(|v| v.name()).unwrap_or("off"),
        if a.hold { ", recording until --stop" } else { "" }
    );
    let say = |tts: &Option<Arc<dyn Tts>>, text: &str| {
        if let (Some(sp), Some(t)) = (&speaker, tts) {
            sp.say(t.clone(), text);
        }
    };

    let mut code = 0;
    loop {
        ctl.set(Phase::Listening);
        crate::ui::emit(parachute_core::ui_event::UiEvent::Listening);
        let rx = crate::ui::tap_level(source.take_receiver()?);
        let heard = hear::hear(&rx, &ctl.stop, stt.clone(), &opts)?;
        drop(rx);
        source.pause();
        ctl.set(Phase::Working);
        report_heard(&heard, stt.name());
        if !heard.text.is_empty() {
            crate::ui::emit(parachute_core::ui_event::UiEvent::Heard {
                text: heard.text.clone(),
            });
        }
        if let Some(path) = &a.save_audio {
            std::fs::write(path, pcm::wav_bytes(&heard.pcm, pcm::RATE))
                .with_context(|| format!("cannot write {}", path.display()))?;
        }
        if heard.text.is_empty() {
            if heard.ended == Ended::Stopped && !a.once {
                break; // an empty toggle ends a hands-free session
            }
            if heard.ended != Ended::NoSpeech || a.once {
                say(&ack, MISSED);
            }
            if a.once || a.audio.is_some() {
                code = 1;
                break;
            }
            source.resume(&a)?;
            continue;
        }
        if utterance::is_stop(&heard.text) {
            say(&ack, STOPPED);
            break;
        }
        say(&ack, ACK);
        let out = crate::run_agent(
            &mut platform,
            &heard.text,
            "segments",
            a.model.as_deref(),
            &mut *approver(a.yes),
            a.max_turns,
            a.verbose,
        )?;
        let agent_done = Instant::now();
        let ack_sound = speaker.as_ref().and_then(|s| {
            s.wait();
            s.take_first_sound()
        });
        let answer = if out.ok {
            let said = parachute_voice::spoken(&out.summary, 200);
            if said.to_lowercase().starts_with("done") {
                said
            } else {
                format!("Done. {said}")
            }
        } else {
            format!(
                "Sorry, I could not finish. {}",
                parachute_voice::spoken(&out.summary, 160)
            )
        };
        say(&voice, &answer);
        let answer_sound = speaker.as_ref().and_then(|s| {
            s.wait();
            s.take_first_sound()
        });
        println!("{} {}", if out.ok { "DONE:" } else { "NOT DONE:" }, out.summary);
        let t = Timing::new(&heard, &out, ack_sound, agent_done, answer_sound);
        if a.json {
            println!("{}", t.json(&heard, &out, stt.name()));
        } else {
            println!("{}", t.line(&heard, &out));
        }
        code = if out.ok { 0 } else { 1 };
        if a.once || a.audio.is_some() {
            break;
        }
        source.resume(&a)?;
    }
    if let Some(sp) = &speaker {
        sp.wait();
    }
    drop(ctl);
    Ok(code)
}

/// A local speech server loads its models on the first request, which can take
/// a second or more. While the user is still talking, send it one tiny request of
/// each kind so the real ones find the models loaded. Cloud backends are left alone.
fn warm_local(stt: &Arc<dyn stt::Stt>, voice: Option<&Arc<dyn Tts>>) {
    if stt.stays_local() {
        let stt = stt.clone();
        std::thread::spawn(move || {
            // A short tone: some servers skip pure silence before loading anything.
            let tone: Vec<i16> = (0..8000)
                .map(|i| ((i as f32 * 0.05).sin() * 3000.0) as i16)
                .collect();
            let _ = stt.transcribe(&tone, pcm::RATE);
        });
    }
    if let Some(v) = voice
        && v.stays_local()
    {
        let v = v.clone();
        std::thread::spawn(move || {
            let _ = v.speak("Ready.", &mut |_, _| false);
        });
    }
}

fn approver(yes: bool) -> Box<dyn parachute_core::agent::policy::Approver> {
    use parachute_core::agent::policy;
    if yes {
        Box::new(policy::AllowAll)
    } else if let Some(pill) = crate::ui::approver() {
        pill
    } else if std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        Box::new(crate::TtyApprover)
    } else {
        // Started from a key binding: nobody can answer, so risky steps are refused.
        Box::new(policy::DenyRisky)
    }
}

fn report_heard(h: &Heard, stt: &str) {
    eprintln!(
        "parachute listen: heard {:?} ({} ms of audio, ended: {:?}, stt {stt}{})",
        h.text,
        h.timing.audio_ms,
        h.ended,
        if h.early_enabled {
            format!(", early used {} discarded {}", h.early.used, h.early.discarded)
        } else {
            String::new()
        }
    );
}

/// Where the audio comes from.
enum Source {
    Mic {
        mic: Option<device::Mic>,
        rx: Option<std::sync::mpsc::Receiver<Vec<i16>>>,
        name: Option<String>,
    },
    File {
        path: PathBuf,
        rx: Option<std::sync::mpsc::Receiver<Vec<i16>>>,
        /// Kept alive so the file keeps playing while it is heard.
        _player: Option<Speaker>,
    },
}

impl Source {
    fn open(a: &ListenArgs) -> Result<Self> {
        match &a.audio {
            Some(path) => {
                let samples = pcm::read_wav(path)?;
                let player = a.play_audio.then(|| {
                    let sp = Speaker::spawn(device::speaker_output());
                    sp.say(Arc::new(Clip(samples.clone())), "");
                    sp
                });
                Ok(Self::File {
                    path: path.clone(),
                    rx: Some(hear::pace(samples, true)),
                    _player: player,
                })
            }
            None => {
                let (mic, rx) = device::Mic::open(a.mic.as_deref())?;
                Ok(Self::Mic {
                    mic: Some(mic),
                    rx: Some(rx),
                    name: a.mic.clone(),
                })
            }
        }
    }

    fn describe(&self) -> String {
        match self {
            Self::Mic { mic, .. } => format!(
                "listening on {:?} ({} Hz)",
                mic.as_ref().map(|m| m.name.as_str()).unwrap_or("?"),
                mic.as_ref().map(|m| m.device_rate).unwrap_or(0)
            ),
            Self::File { path, .. } => format!("listening to {}", path.display()),
        }
    }

    fn take_receiver(&mut self) -> Result<std::sync::mpsc::Receiver<Vec<i16>>> {
        match self {
            Self::Mic { rx, .. } | Self::File { rx, .. } => rx.take().context("the audio source is closed"),
        }
    }

    /// Close the microphone while working, so Parachute does not hear itself.
    fn pause(&mut self) {
        if let Self::Mic { mic, .. } = self
            && let Some(mut m) = mic.take()
        {
            m.stop();
        }
    }

    fn resume(&mut self, _a: &ListenArgs) -> Result<()> {
        if let Self::Mic { mic, rx, name } = self {
            let (m, r) = device::Mic::open(name.as_deref())?;
            *mic = Some(m);
            *rx = Some(r);
        }
        Ok(())
    }
}

/// The timing line: where the time went from the end of speech to the spoken answer.
struct Timing {
    endpoint_ms: Option<u64>,
    stt_ms: u64,
    text_to_ack_ms: Option<u64>,
    speech_to_ack_ms: Option<u64>,
    agent_ms: u64,
    answer_after_agent_ms: Option<u64>,
    speech_to_answer_ms: Option<u64>,
    actions: usize,
}

impl Timing {
    fn new(
        h: &Heard,
        out: &parachute_core::agent::Outcome,
        ack: Option<Instant>,
        agent_done: Instant,
        answer: Option<Instant>,
    ) -> Self {
        let ms = |a: Instant, b: Instant| b.saturating_duration_since(a).as_millis() as u64;
        Self {
            endpoint_ms: h.timing.endpoint_ms,
            stt_ms: h.timing.stt_ms,
            text_to_ack_ms: ack.map(|t| ms(h.text_at, t)),
            speech_to_ack_ms: h.speech_end.zip(ack).map(|(s, t)| ms(s, t)),
            agent_ms: out.ms,
            answer_after_agent_ms: answer.map(|t| ms(agent_done, t)),
            speech_to_answer_ms: h.speech_end.zip(answer).map(|(s, t)| ms(s, t)),
            actions: out.turns.iter().map(|t| t.actions.len()).sum(),
        }
    }

    fn line(&self, h: &Heard, out: &parachute_core::agent::Outcome) -> String {
        let opt = |v: Option<u64>| v.map(|v| format!("{v} ms")).unwrap_or_else(|| "-".into());
        format!(
            "timing: end of speech -> transcript {} (endpoint {} + stt {} ms{}) | first audio {} after transcript ({} after speech) | agent {:.1} s: {} model calls {} ms, {} actions {} ms, observe {} ms, check {} ms | answer audio {} after agent | total {} from end of speech",
            opt(h.timing.speech_end_to_text_ms),
            opt(self.endpoint_ms),
            self.stt_ms,
            if h.early_enabled {
                if h.early.used > 0 {
                    ", early stt used"
                } else {
                    ", early stt not used"
                }
            } else {
                ""
            },
            opt(self.text_to_ack_ms),
            opt(self.speech_to_ack_ms),
            self.agent_ms as f64 / 1000.0,
            out.model_calls,
            out.timing.model_ms,
            self.actions,
            out.timing.run_ms,
            out.timing.observe_ms,
            out.timing.check_ms,
            opt(self.answer_after_agent_ms),
            opt(self.speech_to_answer_ms),
        )
    }

    fn json(&self, h: &Heard, out: &parachute_core::agent::Outcome, stt: &str) -> String {
        serde_json::json!({
            "transcript": h.text,
            "stt": stt,
            "early": {"enabled": h.early_enabled, "used": h.early.used, "discarded": h.early.discarded},
            "audio_ms": h.timing.audio_ms,
            "endpoint_ms": self.endpoint_ms,
            "stt_ms": self.stt_ms,
            "speech_end_to_transcript_ms": h.timing.speech_end_to_text_ms,
            "transcript_to_first_audio_ms": self.text_to_ack_ms,
            "speech_end_to_first_audio_ms": self.speech_to_ack_ms,
            "agent_ms": self.agent_ms,
            "model_calls": out.model_calls,
            "actions": self.actions,
            "timing": out.timing,
            "answer_audio_after_agent_ms": self.answer_after_agent_ms,
            "speech_end_to_answer_audio_ms": self.speech_to_answer_ms,
            "ok": out.ok,
            "summary": out.summary,
        })
        .to_string()
    }
}
