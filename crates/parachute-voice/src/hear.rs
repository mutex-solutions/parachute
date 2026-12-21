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
use crate::pcm::RATE;
use crate::stt::Stt;
use crate::utterance::{clean_transcript, heard_speech};
use crate::vad::{EndReason, Vad, VadConfig, VadEvent};
use anyhow::Result;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

/// How a request is listened for.
#[derive(Debug, Clone, Copy)]
pub struct HearOptions {
    /// End the recording when the VAD hears the end of the utterance.
    pub vad_end: bool,
    pub vad: VadConfig,
    pub early: EarlyMode,
    pub max_s: f32,
    /// Give up when no speech starts within this long.
    pub no_speech_s: f32,
}

impl Default for HearOptions {
    fn default() -> Self {
        Self {
            vad_end: true,
            vad: VadConfig::default(),
            early: EarlyMode::Auto,
            max_s: 60.0,
            no_speech_s: 10.0,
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
    /// End of speech to the end of the recording (VAD hangover, or key release).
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
    /// Wall time of the end of speech, if speech was heard.
    pub speech_end: Option<Instant>,
    /// Wall time the transcript was ready.
    pub text_at: Instant,
    /// The recording itself.
    pub pcm: Vec<i16>,
}

/// Listen to `source` until the request ends, and transcribe it.
pub fn hear(
    source: &Receiver<Vec<i16>>,
    stop: &AtomicBool,
    stt: Arc<dyn Stt>,
    opts: &HearOptions,
) -> Result<Heard> {
    let mut vad = Vad::new(opts.vad);
    let early_enabled = opts.early.enabled_for(stt.as_ref());
    let mut early = early_enabled.then(|| EarlyTranscriber::new(stt.clone(), RATE));
    let mut rec: Vec<i16> = Vec::new();
    let mut started = false;
    let mut speech_end: Option<Instant> = None;
    let mut last_voiced = 0u64;
    let ended = loop {
        if stop.load(Ordering::SeqCst) {
            break Ended::Stopped;
        }
        let chunk = match source.recv_timeout(Duration::from_millis(20)) {
            Ok(c) => c,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break Ended::SourceClosed,
        };
        rec.extend_from_slice(&chunk);
        if let Some(e) = early.as_mut() {
            e.feed(&chunk, &rec);
        }
        let mut vad_end = None;
        for ev in vad.feed(&chunk) {
            match ev {
                VadEvent::Start { .. } => started = true,
                VadEvent::End { reason, .. } => vad_end = Some(reason),
            }
        }
        if started && vad.last_voiced != last_voiced {
            last_voiced = vad.last_voiced;
            speech_end = Some(Instant::now());
        }
        if let Some(reason) = vad_end {
            if opts.vad_end {
                break Ended::Vad(reason);
            }
            // Push-to-talk: the key decides; keep listening for more speech.
        }
        let secs = rec.len() as f32 / RATE as f32;
        if secs >= opts.max_s {
            break Ended::MaxLength;
        }
        if !started && secs >= opts.no_speech_s {
            break Ended::NoSpeech;
        }
    };
    let end = Instant::now();
    let mut text = String::new();
    if heard_speech(&rec, RATE) && ended != Ended::NoSpeech {
        let early_text = early.as_mut().and_then(|e| e.take(Duration::from_secs(30)));
        text = match early_text {
            Some(t) => t,
            None => stt.transcribe(&rec, RATE)?,
        };
        text = clean_transcript(&text);
    }
    let text_at = Instant::now();
    let ms = |d: Duration| d.as_millis() as u64;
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
        speech_end,
        text_at,
        pcm: rec,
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
        assert!((480..=620).contains(&ep), "endpoint {ep}");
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
