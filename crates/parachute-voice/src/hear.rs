//! One request, from audio chunks to a clean transcript, with timings.
//!
//! The source is a channel of mono 16 kHz chunks: the microphone, or a WAV file
//! paced in real time. The recording ends at the first of:
//! - the VAD's end of utterance (unless `vad_end` is off, for push-to-talk hold),
//! - the stop flag (a second key press, or the key release),
//! - the source closing (the file ended),
//! - `max_s`, or `no_speech_s` without any speech, or a microphone that is gone.
//!
//! Then: the `heard_speech` gate, the early transcript when it is still valid,
//! else one transcription of the whole recording, then noise-tag cleaning.

use crate::clock::Clock;
use crate::early::{EarlyMode, EarlyStats, EarlyTranscriber};
use crate::echo;
use crate::pcm::{RATE, rms_dbfs};
use crate::semantic::completeness;
use crate::speaker::{Spoken, Voice};
use crate::stt::Stt;
use crate::turn::{Endpointer, Sense, Smart, TurnConfig, TurnEvent, TurnModel};
use crate::utterance::{clean_transcript, heard_speech, is_stop};
use crate::vad::{EndReason, WINDOW_MS};
use anyhow::{Context, Result};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, channel, sync_channel};
use std::time::{Duration, Instant};

/// The room and the device carry a phrase a little after its last sample was queued.
pub const ECHO_TAIL: Duration = Duration::from_millis(600);
/// Voice needed before the first check whether the user talks over Parachute.
const BARGE_AFTER: Duration = Duration::from_millis(350);
/// ... and the time between two checks.
const BARGE_EVERY: Duration = Duration::from_millis(600);
/// This much voice heard while Parachute was silent proves the user spoke.
const CLEAR_VOICE_MS: u64 = 300;
/// Voice this long after a phrase is not its echo any more ...
const ECHO_LAG: Duration = Duration::from_millis(300);
/// ... and voice that only begins this long after it never was: an echo has no reason
/// to start when the speech is over. (A phrase ends when the device has played it.)
const NEW_VOICE: Duration = Duration::from_millis(50);
/// A gap this long separates two runs of voice.
const RUN_GAP_MS: u32 = 120;
/// Without any samples for this long the microphone is taken for gone; sooner in the
/// middle of a request.
const DEAD: Duration = Duration::from_secs(10);
const DEAD_IN_SPEECH: Duration = Duration::from_secs(3);
/// After the key ends a recording in the middle of a word, what the device and the
/// resampler still hold is waited for.
const RELEASE_TAIL: Duration = Duration::from_millis(80);
const RELEASE_QUIET_MS: u32 = 100;
/// A recording made wholly under Parachute's speech is echo when this share of
/// its words are words Parachute said.
const ECHO_SHARE: f32 = 0.6;
/// The audio model looks at this much of the end of the recording.
const MODEL_WINDOW_S: usize = 8;

/// How a request is listened for.
#[derive(Clone)]
pub struct HearOptions {
    /// End the recording when the endpointer hears the end of the turn. Off: the key
    /// ends a request (answers and stop words still end by their silence).
    pub vad_end: bool,
    pub turn: TurnConfig,
    pub early: EarlyMode,
    /// The longest recording, whatever is heard, in seconds. A longer
    /// `turn.max_utterance_s` wins, except when the key ends the recording.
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
    /// In a session: hear one request only. What is said while Parachute works on it
    /// is neither kept nor transcribed; an answer to a question is.
    pub once: bool,
    /// The time everything here goes by.
    pub clock: Clock,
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
            once: false,
            clock: Clock::default(),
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
    /// It was heard while Parachute spoke, so some of it may still be its voice.
    pub over_own_voice: bool,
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

/// How the session around a recording steers it. [`hear`] alone uses the default.
pub(crate) struct Steer<'a> {
    /// Drop the recording: nobody wants it any more.
    pub quit: &'a dyn Fn() -> bool,
    /// The recording is for a request. An answer to a question or a "stop" always
    /// ends by its silence, and has no time limit to begin in.
    pub request: &'a dyn Fn() -> bool,
    /// Called with true when speech begins, and with false when it was only noise after all.
    pub started: &'a dyn Fn(bool),
}

impl Default for Steer<'_> {
    fn default() -> Self {
        Self {
            quit: &|| false,
            request: &|| true,
            started: &|_| {},
        }
    }
}

/// When each sample was heard. Chunks can wait in the channel while the listener is
/// busy, so the time a chunk is read is only the latest it can have been recorded. A
/// later chunk bounds it too: the audio between them took its time.
#[derive(Default)]
struct Timeline {
    /// (samples up to the end of a chunk, latest time that end was recorded)
    chunks: VecDeque<(u64, Instant)>,
    total: u64,
}

impl Timeline {
    fn push(&mut self, len: usize, now: Instant) {
        self.total += len as u64;
        self.chunks.push_back((self.total, now));
    }

    fn forget_before(&mut self, offset: u64) {
        while self.chunks.front().is_some_and(|c| c.0 < offset) {
            self.chunks.pop_front();
        }
    }

    fn before(at: Instant, samples: u64) -> Instant {
        let d = Duration::from_micros(samples * 1_000_000 / u64::from(RATE));
        at.checked_sub(d).unwrap_or(at)
    }

    /// Bring every chunk's time down to what the later ones allow.
    fn settle(&mut self) {
        let mut later: Option<(u64, Instant)> = None;
        for (end, at) in self.chunks.iter_mut().rev() {
            if let Some((e, t)) = later {
                *at = (*at).min(Self::before(t, e - *end));
            }
            later = Some((*end, *at));
        }
    }

    /// When the sample at `offset` was heard (after [`settle`](Self::settle)).
    fn at(&self, offset: u64) -> Instant {
        let i = self.chunks.partition_point(|c| c.0 < offset);
        match self.chunks.get(i).or(self.chunks.back()) {
            Some((end, at)) => Self::before(*at, end.saturating_sub(offset)),
            None => Instant::now(),
        }
    }
}

/// A finished recording, before speech-to-text.
pub(crate) struct Recording {
    pub ended: Ended,
    /// Speech was heard in it.
    pub started: bool,
    pcm: Vec<i16>,
    /// Stream offset of the first sample of `pcm`.
    from: u64,
    time: Timeline,
    onset: u64,
    last_voiced: u64,
    /// Stream offsets where the voiced windows begin.
    voiced: Vec<u64>,
    early_enabled: bool,
    early: Option<EarlyTranscriber>,
    closed: (Sense, u32),
    barged: bool,
    /// The speaker's generation when the recording ended.
    generation: u64,
    end: Instant,
    open: bool,
}

/// Listen to `source` until the request ends, and transcribe it.
pub fn hear(
    source: &Receiver<Vec<i16>>,
    stop: &AtomicBool,
    stt: Arc<dyn Stt>,
    opts: &HearOptions,
) -> Result<Heard> {
    record(source, stop, stt.clone(), opts, &Steer::default(), &mut None)
        .context("listening was given up")?
        .transcribe(stt.as_ref(), opts)
}

fn early_transcriber(stt: &Arc<dyn Stt>, opts: &HearOptions) -> EarlyTranscriber {
    let mut e = EarlyTranscriber::new(stt.clone(), RATE);
    e.pause_ms = e.pause_ms.min(opts.turn.probe_ms.max(120));
    e.margin_db = opts.turn.margin_db;
    e.min_db = opts.turn.sensitivity_db;
    e
}

/// Record until the request ends. `noise_db` carries the room's noise floor from one
/// recording to the next. `None` when `steer.quit` ended it.
pub(crate) fn record(
    source: &Receiver<Vec<i16>>,
    stop: &AtomicBool,
    stt: Arc<dyn Stt>,
    opts: &HearOptions,
    steer: &Steer,
    noise_db: &mut Option<f32>,
) -> Option<Recording> {
    let mut ep = Endpointer::new(opts.turn);
    if let Some(db) = noise_db {
        ep.set_noise(*db);
    }
    let early_enabled = opts.early.enabled_for(stt.as_ref());
    let mut early = early_enabled.then(|| early_transcriber(&stt, opts));
    let pre_roll = opts.turn.pre_roll_ms as usize * RATE as usize / 1000;
    // Kept while nothing is said: the pre-roll, and what the detector has yet to judge.
    let undecided = (RATE as usize * (90 + 2 * WINDOW_MS as usize)) / 1000;
    // The room before the first word is not part of what the user said.
    let max_s = opts
        .max_s
        .max(opts.turn.max_utterance_s + opts.turn.pre_roll_ms as f32 / 1000.0 + 1.0);
    let mut time = Timeline::default();
    let mut rec: Vec<i16> = Vec::new();
    let mut waited = 0usize;
    let mut started = false;
    let mut onset = 0u64;
    let mut voiced: Vec<u64> = Vec::new();
    let mut utterances = 0;
    let mut closed: Option<(Sense, u32)> = None;
    let mut model_job: Option<(u64, Job<Option<f32>>)> = None;
    let mut barge_job: Option<(u64, Job<String>)> = None;
    let mut last_barge_check: Option<Instant> = None;
    let mut barged = false;
    let mut last_data = opts.clock.now();
    let mut released: Option<Instant> = None;
    let ended = loop {
        if (steer.quit)() {
            return None;
        }
        if released.is_none() && stop.load(Ordering::SeqCst) {
            released = Some(opts.clock.now());
        }
        // Released in the middle of a word: the end of it is still on its way.
        let speaking_now = started && ep.is_active() && ep.silent_ms() < RELEASE_QUIET_MS;
        if let Some(at) = released
            && (!speaking_now || opts.clock.now().duration_since(at) >= RELEASE_TAIL)
        {
            break Ended::Stopped;
        }
        let request = (steer.request)();
        // Push-to-talk (vad_end off): the key decides; keep listening for more speech.
        let vad_end = opts.vad_end || !request;
        let no_speech_s = opts.no_speech_s.filter(|_| request && opts.vad_end && !started);
        let too_late = |waited: usize, idle: Duration| {
            no_speech_s.is_some_and(|n| waited as f32 / RATE as f32 + idle.as_secs_f32() >= n)
        };
        let chunk = match source.recv_timeout(Duration::from_millis(20)) {
            Ok(c) => c,
            Err(RecvTimeoutError::Timeout) => {
                // A microphone sends silence as well; no samples at all means it is gone.
                let idle = opts.clock.now().duration_since(last_data);
                if too_late(waited, idle) {
                    break Ended::NoSpeech;
                }
                if idle >= if started { DEAD_IN_SPEECH } else { DEAD } {
                    eprintln!("parachute: the microphone stopped sending audio");
                    break Ended::SourceClosed;
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => break Ended::SourceClosed,
        };
        let now = opts.clock.now();
        last_data = now;
        time.push(chunk.len(), now);
        if request {
            waited += chunk.len();
        }
        if let Some(level) = &opts.level {
            level.store((rms_dbfs(&chunk) * 10.0) as i32, Ordering::Relaxed);
        }
        rec.extend_from_slice(&chunk);
        let mut turn_end = None;
        for ev in ep.feed(&chunk) {
            match ev {
                TurnEvent::Start { .. } => {
                    utterances += 1;
                    if !started {
                        started = true;
                        onset = ep.onset();
                        let keep = (time.total - onset) as usize + pre_roll;
                        rec.drain(..rec.len().saturating_sub(keep));
                        if let Some(e) = early.as_mut() {
                            e.set_noise(ep.noise_db());
                        }
                        (steer.started)(true);
                    }
                }
                TurnEvent::End {
                    reason: EndReason::OnlyNoise,
                    ..
                } => {
                    // A fan, not a request: go on waiting for one.
                    if utterances == 1 {
                        started = false;
                        (steer.started)(false);
                        utterances = 0;
                        let _ = ep.take_voiced();
                        voiced.clear();
                        barge_job = None;
                        early = early_enabled.then(|| early_transcriber(&stt, opts));
                    }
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
            let keep = pre_roll + undecided + chunk.len();
            rec.drain(..rec.len().saturating_sub(keep));
            time.forget_before(time.total.saturating_sub(keep as u64));
        } else {
            voiced.append(&mut ep.take_voiced());
            if let Some(e) = early.as_mut() {
                e.feed(&chunk, &rec);
            }
        }
        if let Some((reason, sense, silence_ms)) = turn_end
            && vad_end
        {
            closed = Some((sense, silence_ms));
            break Ended::Vad(reason);
        }
        let smart = if vad_end { opts.turn.smart } else { Smart::Off };
        // Judge the pause while it lasts: the words, then the audio model.
        if started
            && smart.uses_text()
            && let Some(pause) = ep.pause()
            && let Some(e) = early.as_mut()
        {
            // Without noise tags, as the request itself will be.
            match e.peek().map(|t| completeness(&clean_transcript(t))) {
                Some(sense) => ep.note_text(pause, sense),
                None if e.pending() => ep.expect_text(pause),
                None => ep.forget_text(),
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
            && opts.barge_in
            && started
            && !barged
        {
            if let Some((generation, job)) = &barge_job
                && let Ok(text) = job.rx.try_recv()
            {
                time.settle();
                let said = said(&voice.spoken_between(time.at(onset), now, ECHO_TAIL));
                if echo::talked_over(&clean_transcript(&text), &said) {
                    barged = voice.cut_if(*generation);
                }
                barge_job = None;
            }
            if !barged
                && barge_job.is_none()
                && ep.is_active()
                && (time.total - onset) * 1000 >= BARGE_AFTER.as_millis() as u64 * u64::from(RATE)
                && last_barge_check.is_none_or(|t| now.duration_since(t) >= BARGE_EVERY)
                && voice.playing_since().is_some()
                && heard_speech(&rec, RATE)
            {
                last_barge_check = Some(now);
                let (stt, pcm) = (stt.clone(), rec.clone());
                barge_job = Some((
                    voice.generation(),
                    Job::spawn(move || stt.transcribe(&pcm, RATE).unwrap_or_default()),
                ));
            }
        }
        if started && rec.len() as f32 / RATE as f32 >= if vad_end { max_s } else { opts.max_s } {
            break Ended::MaxLength;
        }
        if !started && too_late(waited, Duration::ZERO) {
            break Ended::NoSpeech;
        }
    };
    if time.total > 0 {
        *noise_db = Some(ep.noise_db());
    }
    time.settle();
    Some(Recording {
        ended,
        started,
        from: time.total - rec.len() as u64,
        pcm: rec,
        time,
        onset,
        last_voiced: ep.last_voiced(),
        voiced,
        early_enabled,
        early,
        closed: closed.unwrap_or((Sense::Unknown, ep.silent_ms())),
        barged,
        generation: opts.voice.as_ref().map_or(0, Voice::generation),
        end: opts.clock.now(),
        open: ep.is_active(),
    })
}

/// The words of `phrases`, joined.
fn said(phrases: &[Spoken]) -> String {
    let texts: Vec<&str> = phrases.iter().map(|s| s.text.as_str()).collect();
    texts.join(" ")
}

impl Recording {
    /// The voiced windows that cannot be an echo of `phrases`: heard while Parachute
    /// was silent, or part of a run of voice that only began after it had finished.
    fn clear_voice(&self, phrases: &[Spoken]) -> Vec<u64> {
        let gap = u64::from(RUN_GAP_MS + WINDOW_MS) * u64::from(RATE) / 1000;
        let mut run = self.onset;
        let mut last = self.onset;
        let mut clear = Vec::new();
        for &w in &self.voiced {
            if w > last + gap {
                run = w;
            }
            last = w;
            let (at, began) = (self.time.at(w), self.time.at(run));
            if phrases.iter().all(|p| {
                at < p.start
                    || p.end
                        .is_some_and(|e| at >= e + ECHO_LAG || began >= e + NEW_VOICE)
            }) {
                clear.push(w);
            }
        }
        clear
    }

    /// The recording without the time from the start of each phrase to the first
    /// clear voice after it.
    fn without(&self, phrases: &[Spoken], clear: &[u64]) -> Vec<i16> {
        let before = 100 * u64::from(RATE) / 1000;
        let mut out = Vec::new();
        for (i, s) in self.pcm.chunks(160).enumerate() {
            let offset = self.from + 160 * i as u64;
            let at = self.time.at(offset);
            let hidden = phrases.iter().any(|p| {
                at >= p.start
                    && p.end.is_none_or(|e| {
                        let back = clear.iter().find(|w| self.time.at(**w) >= e);
                        at < e || back.is_none_or(|w| offset + before < *w)
                    })
            });
            if !hidden {
                out.extend_from_slice(s);
            }
        }
        out
    }

    /// Transcribe it, and take Parachute's own voice out of the text.
    pub(crate) fn transcribe(mut self, stt: &dyn Stt, opts: &HearOptions) -> Result<Heard> {
        let speech_start = self.started.then(|| self.time.at(self.onset));
        let speech_end = self.started.then(|| self.time.at(self.last_voiced));
        let (mut text, mut echo_only, mut over_own_voice) = (String::new(), false, false);
        if self.started && self.ended != Ended::NoSpeech {
            let phrases = match (&opts.voice, speech_start) {
                (Some(v), Some(since)) => v.spoken_between(since, self.end, ECHO_TAIL),
                _ => Vec::new(),
            };
            let clear = self.clear_voice(&phrases);
            let clear_ms = clear.len() as u64 * u64::from(WINDOW_MS);
            over_own_voice = !phrases.is_empty()
                && clear_ms < CLEAR_VOICE_MS
                && clear.len() < self.voiced.len()
                && !self.barged;
            (text, echo_only) = self.words(stt, opts, &phrases, &clear, over_own_voice)?;
        }
        let text_at = opts.clock.now();
        let ms = |d: Duration| d.as_millis() as u64;
        Ok(Heard {
            text,
            ended: self.ended,
            timing: HearTiming {
                audio_ms: self.pcm.len() as u64 * 1000 / u64::from(RATE),
                endpoint_ms: speech_end.map(|s| ms(self.end.saturating_duration_since(s))),
                stt_ms: ms(text_at - self.end),
                speech_end_to_text_ms: speech_end.map(|s| ms(text_at.saturating_duration_since(s))),
            },
            early_enabled: self.early_enabled,
            early: self.early.map(|e| e.stats).unwrap_or_default(),
            speech_start,
            speech_end,
            text_at,
            open: self.open,
            pcm: self.pcm,
            sense: self.closed.0,
            silence_ms: self.closed.1,
            barged: self.barged,
            echo_only,
            over_own_voice,
        })
    }

    /// (what the user said, whether all that was heard was Parachute's own voice)
    fn words(
        &mut self,
        stt: &dyn Stt,
        opts: &HearOptions,
        phrases: &[Spoken],
        clear: &[u64],
        over_own_voice: bool,
    ) -> Result<(String, bool)> {
        let trimmed =
            (!opts.barge_in && clear.len() < self.voiced.len()).then(|| self.without(phrases, clear));
        if trimmed.is_some() && over_own_voice {
            return Ok((String::new(), true));
        }
        let pcm = trimmed.as_deref().unwrap_or(&self.pcm);
        if !heard_speech(pcm, RATE) {
            return Ok((String::new(), false));
        }
        let early = match &trimmed {
            Some(_) => None,
            None => self.early.as_mut().and_then(|e| e.take(Duration::from_secs(30))),
        };
        let text = match early.map_or_else(|| stt.transcribe(pcm, RATE), Ok) {
            Ok(t) => clean_transcript(&t),
            // Its own voice, not understood: no reason to say sorry, which would be
            // heard and not understood again.
            Err(e) if over_own_voice => {
                eprintln!("parachute: could not transcribe what was heard over the speech: {e:#}");
                String::new()
            }
            Err(e) => return Err(e),
        };
        if text.is_empty() {
            return Ok((text, over_own_voice));
        }
        if clear.len() == self.voiced.len() || trimmed.is_some() {
            return Ok((text, false));
        }
        let said = said(phrases);
        let mut mine = echo::strip(&text, &said);
        // All of it was heard while Parachute spoke: scrambled echo.
        if over_own_voice && !is_stop(&mine) && echo::shared(&text, &said) >= ECHO_SHARE {
            mine.clear();
        }
        // Recognized only now: the speech it was said over may still be going on.
        if let Some(voice) = &opts.voice
            && !self.barged
            && !mine.is_empty()
            && (!over_own_voice || echo::talked_over(&text, &said))
            && voice.playing_since().is_some_and(|p| p <= self.end)
        {
            self.barged = voice.cut_if(self.generation);
        }
        let echo_only = mine.is_empty();
        Ok((mine, echo_only))
    }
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

/// A source that moves a manual [`Clock`] by the audio it sends, in step with the
/// listener: a chunk is handed over once the one before it has been judged, so a busy
/// computer makes a test slower and changes nothing it hears. Drop the receiver when
/// nobody listens any more: a send waits for as long as somebody might.
#[derive(Clone)]
pub struct Paced {
    tx: SyncSender<Vec<i16>>,
    clock: Clock,
}

impl Paced {
    pub fn new(clock: &Clock) -> (Self, Receiver<Vec<i16>>) {
        // No buffer: a send ends when the listener takes the chunk.
        let (tx, rx) = sync_channel(0);
        let clock = clock.clone();
        (Self { tx, clock }, rx)
    }

    /// Record `chunk`: when this returns, its time has passed and the listener has
    /// drawn its conclusions (a request it ended is on its way to speech-to-text).
    /// False when nobody listens any more.
    pub fn send(&self, chunk: &[i16]) -> bool {
        self.clock.advance(Duration::from_micros(
            chunk.len() as u64 * 1_000_000 / u64::from(RATE),
        ));
        // The listener takes the empty chunk only when it is done with the first.
        self.tx.send(chunk.to_vec()).is_ok() && self.settle()
    }

    /// Record `samples` in chunks of 20 ms.
    pub fn play(&self, samples: &[i16]) -> bool {
        samples.chunks((RATE / 50) as usize).all(|c| self.send(c))
    }

    /// Wait until the listener has looked at everything sent and at its flags.
    pub fn settle(&self) -> bool {
        self.tx.send(Vec::new()).is_ok() && self.tx.send(Vec::new()).is_ok()
    }
}

/// [`pace`] in real time, in the time of a manual `clock`. It never hurries to catch up,
/// so what does not go by the clock (speech-to-text) keeps its share of the time.
pub fn pace_on(clock: &Clock, samples: Vec<i16>) -> Receiver<Vec<i16>> {
    let (source, rx) = Paced::new(clock);
    std::thread::spawn(move || {
        for c in samples.chunks((RATE / 50) as usize) {
            if !source.send(c) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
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
        let clock = Clock::manual();
        let h = hear(
            &pace_on(&clock, audio()),
            &stop,
            Arc::new(Fixed(" [music] open files ", true)),
            &HearOptions {
                clock,
                ..HearOptions::default()
            },
        )
        .unwrap();
        assert_eq!(h.text, "open files");
        assert_eq!(h.ended, Ended::Vad(EndReason::Silence));
        let ep = h.timing.endpoint_ms.unwrap();
        let want = TurnConfig::default().silence_ms as u64;
        assert!((want - 20..=want + 120).contains(&ep), "endpoint {ep}");
        assert!(h.early_enabled && h.early.used == 1, "{:?}", h.early);
        // The 100 ms transcription ran inside the hangover.
        assert!(h.early.wait_ms < 100, "{:?}", h.early);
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
        let (source, rx) = Paced::new(&Clock::default());
        let flag = std::sync::Arc::new(AtomicBool::new(false));
        let f2 = flag.clone();
        let t = std::thread::spawn(move || {
            assert!(source.play(&audio()), "it ended before the key");
            f2.store(true, Ordering::SeqCst);
            source // open until the recording has ended
        });
        let h = hear(&rx, &flag, Arc::new(Fixed("go", false)), &opts).unwrap();
        t.join().unwrap();
        assert_eq!(h.ended, Ended::Stopped);
        assert_eq!(h.text, "go");
    }
}
