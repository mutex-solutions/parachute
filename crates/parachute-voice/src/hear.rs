//! One request, from audio chunks to a clean transcript, with timings.
//!
//! The source is a channel of mono 16 kHz chunks: the microphone, or a WAV file
//! paced in real time. The recording ends at the first of:
//! - the VAD's end of utterance (unless `vad_end` is off, for push-to-talk hold),
//! - the stop flag (a second key press, or the key release),
//! - the source closing (the file ended),
//! - `max_s`, or `no_speech_s` without any speech.
//!
//! Then: the `heard_speech` gate, the early transcript when it is still valid,
//! else one transcription of the whole recording, then noise-tag cleaning.

use crate::early::{EarlyMode, EarlyStats, EarlyTranscriber};
use crate::echo;
use crate::pcm::{RATE, rms_dbfs};
use crate::semantic::completeness;
use crate::speaker::Voice;
use crate::stt::Stt;
use crate::turn::{Endpointer, Sense, TurnConfig, TurnEvent, TurnModel};
use crate::utterance::{clean_transcript, heard_speech};
use crate::vad::EndReason;
use anyhow::Result;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

/// The room and the device carry a phrase a little after its last sample was queued.
pub const ECHO_TAIL: Duration = Duration::from_millis(600);
/// Voice needed before the first check whether the user talks over Parachute.
const BARGE_AFTER: Duration = Duration::from_millis(350);
/// ... and the time between two checks.
const BARGE_EVERY: Duration = Duration::from_millis(600);
/// This much voice heard while Parachute was silent proves the user spoke.
const CLEAR_VOICE_MS: u64 = 300;
/// A recording made wholly under Parachute's speech is echo when this share of
/// its words are words Parachute said.
const ECHO_SHARE: f32 = 0.6;
/// The audio model looks at this much of the end of the recording.
const MODEL_WINDOW_S: usize = 8;

/// How a request is listened for.
#[derive(Clone)]
pub struct HearOptions {
    /// End the recording when the endpointer hears the end of the turn.
    pub vad_end: bool,
    pub turn: TurnConfig,
    pub early: EarlyMode,
    /// The longest recording, whatever is heard, in seconds.
    pub max_s: f32,
    /// Give up when no speech starts within this long. `None`: wait until stopped.
    pub no_speech_s: Option<f32>,
    /// An audio model that judges pauses (see [`crate::turn`]).
    pub model: Option<Arc<dyn TurnModel>>,
    /// Parachute's own voice. With it, hearing goes on while Parachute speaks:
    /// what the microphone picks up of that speech is removed from the transcript,
    /// and when the user talks over it the speech is cut (barge-in).
    pub voice: Option<Voice>,
    /// With `voice`: let the user talk over Parachute. Off: whatever is heard
    /// while Parachute speaks is dropped, for rooms where the microphone hears the
    /// speakers too well for the word check to work.
    pub barge_in: bool,
    /// The current microphone level in tenths of dBFS, updated with every chunk,
    /// for a level meter.
    pub level: Option<Arc<AtomicI32>>,
}

impl Default for HearOptions {
    fn default() -> Self {
        Self {
            vad_end: true,
            turn: TurnConfig::default(),
            early: EarlyMode::Auto,
            max_s: 60.0,
            no_speech_s: Some(10.0),
            model: None,
            voice: None,
            barge_in: true,
            level: None,
        }
    }
}

/// Why the recording ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    Vad(EndReason),
    Stopped,
    SourceClosed,
    MaxLength,
    NoSpeech,
}

/// When things happened. Speech end is the wall time at which the last voiced
/// window arrived; for a real-time source that is when the speaker stopped.
#[derive(Debug, Clone, Copy, Default)]
pub struct HearTiming {
    /// Recording length.
    pub audio_ms: u64,
    /// End of speech to the end of the recording (the silence waited, or key release).
    pub endpoint_ms: Option<u64>,
    /// End of the recording to the transcript.
    pub stt_ms: u64,
    /// End of speech to the transcript.
    pub speech_end_to_text_ms: Option<u64>,
}

/// One heard request.
#[derive(Debug, Clone)]
pub struct Heard {
    /// The cleaned transcript; empty when nothing was said.
    pub text: String,
    pub ended: Ended,
    pub timing: HearTiming,
    /// Whether early transcription ran, and how it went.
    pub early_enabled: bool,
    pub early: EarlyStats,
    /// Wall time speech started, if it did.
    pub speech_start: Option<Instant>,
    /// Wall time of the end of speech, if speech was heard.
    pub speech_end: Option<Instant>,
    /// Wall time the transcript was ready.
    pub text_at: Instant,
    /// The recording itself, from the pre-roll before the first word.
    pub pcm: Vec<i16>,
    /// How finished the request sounded when the turn closed, and after how much silence.
    pub sense: Sense,
    pub silence_ms: u32,
    /// The user talked over Parachute's speech, which was cut.
    pub barged: bool,
    /// Something was heard, but all of it was Parachute's own voice.
    pub echo_only: bool,
    /// Whether an utterance was still open when the recording ended.
    pub open: bool,
}

/// A transcription running on a worker thread.
struct Job<T> {
    rx: Receiver<T>,
}

impl<T: Send + 'static> Job<T> {
    fn spawn(f: impl FnOnce() -> T + Send + 'static) -> Self {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(f());
        });
        Self { rx }
    }
}

/// Listen to `source` until the request ends, and transcribe it.
pub fn hear(
    source: &Receiver<Vec<i16>>,
    stop: &AtomicBool,
    stt: Arc<dyn Stt>,
    opts: &HearOptions,
) -> Result<Heard> {
    let mut ep = Endpointer::new(opts.turn);
    let early_enabled = opts.early.enabled_for(stt.as_ref());
    let mut early = early_enabled.then(|| {
        let mut e = EarlyTranscriber::new(stt.clone(), RATE);
        e.pause_ms = e.pause_ms.min(opts.turn.probe_ms.max(120));
        e.margin_db = opts.turn.margin_db;
        e.min_db = opts.turn.sensitivity_db;
        e
    });
    let smart = if opts.vad_end {
        opts.turn.smart
    } else {
        crate::turn::Smart::Off
    };
    let pre_roll = opts.turn.pre_roll_ms as usize * RATE as usize / 1000;
    let mut rec: Vec<i16> = Vec::new();
    let mut heard_total = 0usize;
    let mut started = false;
    let mut speech_start: Option<Instant> = None;
    let mut speech_end: Option<Instant> = None;
    let mut last_voiced = 0u64;
    let mut closed: Option<(Sense, u32)> = None;
    let mut model_job: Option<(u64, Job<Option<f32>>)> = None;
    let mut barge_job: Option<Job<String>> = None;
    let mut last_barge_check: Option<Instant> = None;
    let mut barged = false;
    let mut over_voice = false;
    let listening_since = Instant::now();
    // Voice heard while Parachute was silent: it cannot be an echo.
    let mut clear_voice_ms = 0u64;
    let ended = loop {
        if stop.load(Ordering::SeqCst) {
            break Ended::Stopped;
        }
        let chunk = match source.recv_timeout(Duration::from_millis(20)) {
            Ok(c) => c,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break Ended::SourceClosed,
        };
        heard_total += chunk.len();
        if let Some(level) = &opts.level {
            level.store((rms_dbfs(&chunk) * 10.0) as i32, Ordering::Relaxed);
        }
        rec.extend_from_slice(&chunk);
        let mut turn_end = None;
        for ev in ep.feed(&chunk) {
            match ev {
                TurnEvent::Start { .. } => {
                    started = true;
                    speech_start = Some(Instant::now());
                }
                TurnEvent::End {
                    reason,
                    sense,
                    silence_ms,
                    ..
                } => turn_end = Some((reason, sense, silence_ms)),
            }
        }
        if !started {
            // Nothing said yet: keep only the pre-roll, so a long wait costs no memory
            // and no speech-to-text time, and the first word is whole.
            if rec.len() > pre_roll {
                rec.drain(..rec.len() - pre_roll);
            }
        } else if let Some(e) = early.as_mut() {
            e.feed(&chunk, &rec);
        }
        if started && ep.last_voiced() != last_voiced {
            last_voiced = ep.last_voiced();
            let now = Instant::now();
            speech_end = Some(now);
            if let Some(voice) = &opts.voice
                && !voice.spoke_since(now, ECHO_TAIL)
            {
                clear_voice_ms += chunk.len() as u64 * 1000 / u64::from(RATE);
            }
        }
        // Push-to-talk (vad_end off): the key decides; keep listening for more speech.
        if let Some((reason, sense, silence_ms)) = turn_end
            && opts.vad_end
        {
            closed = Some((sense, silence_ms));
            break Ended::Vad(reason);
        }
        // Judge the pause while it lasts: the words, then the audio model.
        if started
            && smart.uses_text()
            && let Some(pause) = ep.pause()
            && let Some(e) = early.as_mut()
        {
            match e.peek().map(completeness) {
                Some(sense) => ep.note_text(pause, sense),
                None if e.pending() => ep.expect_text(pause),
                None => {}
            }
        }
        if started
            && smart.uses_model()
            && let Some(model) = &opts.model
        {
            if let Some((pause, job)) = &model_job
                && let Ok(p) = job.rx.try_recv()
            {
                ep.note_model(*pause, p);
                model_job = None;
            }
            if model_job.is_none()
                && let Some(pause) = ep.probe()
                && !ep.model_asked(pause)
            {
                let model = model.clone();
                let from = rec.len().saturating_sub(MODEL_WINDOW_S * RATE as usize);
                let pcm = rec[from..].to_vec();
                ep.expect_model(pause);
                model_job = Some((
                    pause,
                    Job::spawn(move || model.complete_probability(&pcm, RATE).ok()),
                ));
            }
        }
        // The user talking over Parachute: check the words, since the microphone
        // may be hearing only the speakers.
        if let Some(voice) = &opts.voice
            && started
            && !barged
        {
            let speaking = voice.speaking();
            over_voice |= speaking;
            if let Some(job) = &barge_job
                && let Ok(text) = job.rx.try_recv()
            {
                barge_job = None;
                let said = voice.said_since(speech_start.unwrap_or(listening_since), ECHO_TAIL);
                if !echo::strip(&clean_transcript(&text), &said).is_empty() {
                    voice.cut();
                    barged = true;
                }
            }
            let now = Instant::now();
            if speaking
                && opts.barge_in
                && !barged
                && barge_job.is_none()
                && ep.is_active()
                && speech_start.is_some_and(|s| now.duration_since(s) >= BARGE_AFTER)
                && last_barge_check.is_none_or(|t| now.duration_since(t) >= BARGE_EVERY)
            {
                last_barge_check = Some(now);
                let (stt, pcm) = (stt.clone(), rec.clone());
                barge_job = Some(Job::spawn(move || stt.transcribe(&pcm, RATE).unwrap_or_default()));
            }
        }
        let secs = if started { rec.len() } else { heard_total } as f32 / RATE as f32;
        if started && secs >= opts.max_s {
            break Ended::MaxLength;
        }
        if !started && opts.no_speech_s.is_some_and(|n| secs >= n) {
            break Ended::NoSpeech;
        }
    };
    let end = Instant::now();
    let mut text = String::new();
    let mut echo_only = false;
    if started && heard_speech(&rec, RATE) && ended != Ended::NoSpeech {
        let early_text = early.as_mut().and_then(|e| e.take(Duration::from_secs(30)));
        text = match early_text {
            Some(t) => t,
            None => stt.transcribe(&rec, RATE)?,
        };
        text = clean_transcript(&text);
        if let Some(voice) = &opts.voice {
            let since = speech_start.unwrap_or(listening_since);
            let said = voice.said_since(since, ECHO_TAIL);
            if (over_voice || !said.is_empty()) && !text.is_empty() {
                let mut mine = echo::strip(&text, &said);
                // All of it was heard while Parachute spoke: scrambled echo, or (with
                // barge-in off) not to be trusted at all.
                let inside = clear_voice_ms < CLEAR_VOICE_MS && !barged;
                if inside && (!opts.barge_in || echo::shared(&text, &said) >= ECHO_SHARE) {
                    mine.clear();
                }
                echo_only = mine.is_empty();
                text = mine;
            }
        }
    }
    let text_at = Instant::now();
    let ms = |d: Duration| d.as_millis() as u64;
    let (sense, silence_ms) = closed.unwrap_or((Sense::Unknown, ep.silent_ms()));
    Ok(Heard {
        text,
        ended,
        timing: HearTiming {
            audio_ms: rec.len() as u64 * 1000 / u64::from(RATE),
            endpoint_ms: speech_end.map(|s| ms(end.saturating_duration_since(s))),
            stt_ms: ms(text_at - end),
            speech_end_to_text_ms: speech_end.map(|s| ms(text_at.saturating_duration_since(s))),
        },
        early_enabled,
        early: early.map(|e| e.stats).unwrap_or_default(),
        speech_start,
        speech_end,
        text_at,
        open: ep.is_active(),
        pcm: rec,
        sense,
        silence_ms,
        barged,
        echo_only,
    })
}

/// Feed `samples` into a channel in real time (20 ms chunks), on a thread. The
/// channel closes when the samples run out. With `realtime` off, as fast as possible.
pub fn pace(samples: Vec<i16>, realtime: bool) -> Receiver<Vec<i16>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let step = (RATE / 50) as usize;
        let t0 = Instant::now();
        for (i, c) in samples.chunks(step).enumerate() {
            if realtime {
                let due = t0 + Duration::from_millis(20 * i as u64);
                if let Some(wait) = due.checked_duration_since(Instant::now()) {
                    std::thread::sleep(wait);
                }
            }
            if tx.send(c.to_vec()).is_err() {
                return;
            }
        }
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vad::tests::{speech, tone};

    struct Fixed(&'static str, bool);

    impl Stt for Fixed {
        fn name(&self) -> &str {
            "fixed"
        }
        fn stays_local(&self) -> bool {
            self.1
        }
        fn transcribe(&self, _pcm: &[i16], _rate: u32) -> Result<String> {
            std::thread::sleep(Duration::from_millis(100));
            Ok(self.0.to_string())
        }
    }

    fn audio() -> Vec<i16> {
        let mut a = tone(300, 0.0);
        a.extend(speech(900));
        a.extend(tone(1500, 0.0));
        a
    }

    #[test]
    fn vad_ends_a_paced_file_and_early_stt_saves_the_wait() {
        let stop = AtomicBool::new(false);
        let h = hear(
            &pace(audio(), true),
            &stop,
            Arc::new(Fixed(" [music] open files ", true)),
            &HearOptions::default(),
        )
        .unwrap();
        assert_eq!(h.text, "open files");
        assert_eq!(h.ended, Ended::Vad(EndReason::Silence));
        let ep = h.timing.endpoint_ms.unwrap();
        let want = TurnConfig::default().silence_ms as u64;
        assert!((want - 20..=want + 120).contains(&ep), "endpoint {ep}");
        assert!(h.early_enabled && h.early.used == 1, "{:?}", h.early);
        // The 100 ms transcription ran inside the hangover.
        assert!(h.timing.stt_ms < 60, "stt {}", h.timing.stt_ms);
    }

    #[test]
    fn cloud_stt_has_no_early_run_and_silence_is_not_sent() {
        let stop = AtomicBool::new(false);
        let opts = HearOptions::default();
        let h = hear(&pace(audio(), false), &stop, Arc::new(Fixed("x", false)), &opts).unwrap();
        assert!(!h.early_enabled);
        assert!(h.timing.stt_ms >= 100);
        let h = hear(
            &pace(tone(2000, 0.0), false),
            &stop,
            Arc::new(Fixed("ghost words", false)),
            &opts,
        )
        .unwrap();
        assert_eq!(h.text, "");
        assert_eq!(h.ended, Ended::SourceClosed);
    }

    #[test]
    fn hold_mode_ignores_the_vad_and_stops_on_the_flag() {
        let opts = HearOptions {
            vad_end: false,
            ..Default::default()
        };
        let (tx, rx) = std::sync::mpsc::channel();
        for c in audio().chunks(320) {
            tx.send(c.to_vec()).unwrap();
        }
        let flag = std::sync::Arc::new(AtomicBool::new(false));
        let f2 = flag.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            f2.store(true, Ordering::SeqCst);
        });
        let h = hear(&rx, &flag, Arc::new(Fixed("go", false)), &opts).unwrap();
        t.join().unwrap();
        drop(tx);
        assert_eq!(h.ended, Ended::Stopped);
        assert_eq!(h.text, "go");
    }
}
