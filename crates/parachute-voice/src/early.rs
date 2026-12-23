// SPDX-License-Identifier: MIT
// Ported to Rust from freefall 67d3757, src/freefall/audio/early.py
// (EarlyTranscriber, check_mode), Copyright (c) 2026 Freefall contributors.
// Changed: runs on a thread instead of an asyncio task. A superseded run is
// detached, not awaited, so the full transcription never queues behind it.
// See NOTICE at the repository root.

//! Early transcription: start speech-to-text in the pause at the end of a request,
//! before the recording ends.
//!
//! People stop talking a few hundred milliseconds before they release the talk key,
//! and the VAD waits 500 ms of silence before it closes an utterance. Here, once the
//! speaker has been quiet for `pause_ms`, what was said so far is transcribed at
//! once. When the recording then ends with nothing but quiet after that point, that
//! transcript is the answer. If the speaker talks again, it is thrown away and the
//! recording is transcribed in full as before.
//!
//! Talking again is judged more strictly than speech is found: after the snapshot,
//! any sound more than `after_margin_db` above the noise floor drops it, so a soft
//! last word still counts.

use crate::pcm::rms_dbfs;
use crate::stt::Stt;
use crate::utterance::{SILENCE_DBFS, heard_speech};
use anyhow::{Result, bail};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

/// `PARACHUTE_STT_EARLY`: `auto` (only for speech-to-text that stays on this
/// computer or LAN), `on` (also cloud, which may then be called twice), `off`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EarlyMode {
    Auto,
    On,
    Off,
}

impl EarlyMode {
    pub fn parse(value: Option<&str>) -> Result<Self> {
        match value.map(|v| v.trim().to_lowercase()).as_deref() {
            None | Some("") | Some("auto") => Ok(Self::Auto),
            Some("on") => Ok(Self::On),
            Some("off") => Ok(Self::Off),
            Some(other) => bail!("PARACHUTE_STT_EARLY must be auto, on or off (got {other:?})"),
        }
    }

    /// Whether early transcription runs with `stt`.
    pub fn enabled_for(self, stt: &dyn Stt) -> bool {
        match self {
            Self::Off => false,
            Self::On => true,
            Self::Auto => stt.stays_local(),
        }
    }
}

/// Counters for one recording.
#[derive(Debug, Clone, Copy, Default)]
pub struct EarlyStats {
    /// Early transcriptions begun.
    pub started: u32,
    /// ... whose transcript became the answer.
    pub used: u32,
    /// ... dropped because the speaker went on.
    pub discarded: u32,
    /// Last use: how long the end of the recording still waited for it.
    pub wait_ms: u64,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum Level {
    Voice,
    Sound,
    Quiet,
}

/// Watches one recording as it arrives and transcribes it early.
pub struct EarlyTranscriber {
    stt: Arc<dyn Stt>,
    rate: u32,
    pub pause_ms: u32,
    pub margin_db: f32,
    pub min_db: f32,
    pub after_margin_db: f32,
    pub after_min_db: f32,
    noise_db: f32,
    pub stats: EarlyStats,
    heard: bool,
    silent: u64,
    valid: bool,
    task: Option<Receiver<Result<String>>>,
    /// The transcript of the valid run, once it has arrived.
    done: Option<String>,
    running: bool,
    /// This pause had its run: a failed one is not repeated before new sound.
    tried: bool,
    /// Runs whose speech-to-text has not returned, superseded ones included.
    in_flight: Arc<AtomicUsize>,
    rest: Vec<i16>,
}

/// At most this many early runs at a time: a slow server must not collect them.
const MAX_IN_FLIGHT: usize = 2;

impl EarlyTranscriber {
    pub fn new(stt: Arc<dyn Stt>, rate: u32) -> Self {
        Self {
            stt,
            rate,
            pause_ms: 250,
            margin_db: 12.0,
            min_db: -45.0,
            after_margin_db: 6.0,
            after_min_db: SILENCE_DBFS + 3.0,
            noise_db: -60.0,
            stats: EarlyStats::default(),
            heard: false,
            silent: 0,
            valid: false,
            task: None,
            done: None,
            running: false,
            tried: false,
            in_flight: Arc::default(),
            rest: Vec::new(),
        }
    }

    /// The room's noise floor as the main detector knows it. This one only hears the
    /// recording, which begins with speech.
    pub fn set_noise(&mut self, db: f32) {
        self.noise_db = db;
    }

    fn window(&self) -> usize {
        (self.rate as usize * 30 / 1000).max(1)
    }

    fn level(&mut self, w: &[i16]) -> Level {
        let db = rms_dbfs(w);
        if db > self.min_db.max(self.noise_db + self.margin_db) {
            return Level::Voice;
        }
        let sound = db > self.after_min_db.max(self.noise_db + self.after_margin_db);
        // Before any voice the floor follows the room freely; after it, only quiet
        // moves it, so a soft last word cannot lift the floor over itself.
        if !self.heard || !sound {
            self.noise_db = 0.95 * self.noise_db + 0.05 * db;
        }
        if sound { Level::Sound } else { Level::Quiet }
    }

    /// Feed `chunk` after appending it to `recording` (the whole recording so far).
    pub fn feed(&mut self, chunk: &[i16], recording: &[i16]) {
        self.rest.extend_from_slice(chunk);
        let step = self.window();
        let whole = self.rest.len() - self.rest.len() % step;
        let data: Vec<i16> = self.rest.drain(..whole).collect();
        for w in data.chunks(step) {
            let level = self.level(w);
            if level == Level::Quiet || (level == Level::Sound && !self.heard) {
                self.silent += w.len() as u64;
                continue;
            }
            if level == Level::Voice {
                self.heard = true;
            }
            self.silent = 0;
            self.tried = false;
            if self.task.is_some() && self.valid {
                // They went on talking, maybe softly: the early transcript is incomplete.
                self.valid = false;
                self.stats.discarded += 1;
            }
        }
        self.poll();
        if self.heard
            && self.silent * 1000 >= u64::from(self.pause_ms) * u64::from(self.rate)
            && !self.valid
            && !self.running
            && !self.tried
            && self.in_flight.load(Ordering::SeqCst) < MAX_IN_FLIGHT
            && heard_speech(recording, self.rate)
        {
            self.start(recording.to_vec());
        }
    }

    /// Notice a finished run, so a new one may start.
    fn poll(&mut self) {
        if !self.running || self.valid {
            return;
        }
        // A superseded run: drop it, whether done or not (its thread ends on its own).
        self.task = None;
        self.done = None;
        self.running = false;
    }

    fn start(&mut self, pcm: Vec<i16>) {
        let (tx, rx) = channel();
        let stt = self.stt.clone();
        let rate = self.rate;
        let in_flight = self.in_flight.clone();
        in_flight.fetch_add(1, Ordering::SeqCst);
        std::thread::spawn(move || {
            let text = stt.transcribe(&pcm, rate);
            in_flight.fetch_sub(1, Ordering::SeqCst);
            let _ = tx.send(text);
        });
        self.tried = true;
        self.task = Some(rx);
        self.done = None;
        self.running = true;
        self.valid = true;
        self.stats.started += 1;
    }

    /// True while a transcript that still covers everything said is being made.
    pub fn pending(&self) -> bool {
        self.valid && self.running && self.done.is_none() && self.task.is_some()
    }

    /// The early transcript, if it has arrived and nothing was said after it. The
    /// transcript stays available to [`take`](Self::take). Used to judge a pause
    /// while it lasts (see [`crate::turn`]).
    pub fn peek(&mut self) -> Option<&str> {
        if !self.valid {
            return None;
        }
        if self.done.is_none()
            && let Some(task) = &self.task
            && let Ok(result) = task.try_recv()
        {
            match result {
                Ok(text) => self.done = Some(text),
                // A failed run: a new one may start at the next pause.
                Err(_) => {
                    self.valid = false;
                    self.task = None;
                    self.running = false;
                }
            }
        }
        self.done.as_deref()
    }

    /// When the recording ends: the early transcript if it covers everything that
    /// was said, else `None` and the caller transcribes the whole recording.
    pub fn take(&mut self, timeout: Duration) -> Option<String> {
        let (task, valid, done) = (self.task.take(), self.valid, self.done.take());
        self.valid = false;
        self.running = false;
        let task = task?;
        if !valid {
            return None;
        }
        let t0 = Instant::now();
        let text = match done {
            Some(t) => t,
            None => task.recv_timeout(timeout).ok()?.ok()?,
        };
        if text.trim().is_empty() {
            return None;
        }
        self.stats.used += 1;
        self.stats.wait_ms = t0.elapsed().as_millis() as u64;
        Some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vad::tests::{speech, tone};
    use std::sync::atomic::{AtomicU32, Ordering};

    /// Says how many samples it was given, after a delay.
    struct Counting {
        calls: AtomicU32,
        delay: Duration,
    }

    impl Stt for Counting {
        fn name(&self) -> &str {
            "fake"
        }
        fn stays_local(&self) -> bool {
            true
        }
        fn transcribe(&self, pcm: &[i16], _rate: u32) -> Result<String> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(self.delay);
            Ok(format!("{} samples", pcm.len()))
        }
    }

    fn feed_all(e: &mut EarlyTranscriber, audio: &[i16]) -> Vec<i16> {
        let mut rec = Vec::new();
        for c in audio.chunks(480) {
            rec.extend_from_slice(c);
            e.feed(c, &rec);
        }
        rec
    }

    #[test]
    fn a_quiet_end_uses_the_early_transcript() {
        let stt = Arc::new(Counting {
            calls: AtomicU32::new(0),
            delay: Duration::from_millis(50),
        });
        let mut e = EarlyTranscriber::new(stt.clone(), 16000);
        let mut audio = speech(900);
        audio.extend(tone(600, 0.0));
        feed_all(&mut e, &audio);
        let text = e.take(Duration::from_secs(60)).unwrap();
        // speech(900) is 960 ms long; the snapshot was taken 250 ms into the pause,
        // rounded up to the 30 ms window and the 30 ms chunk.
        let n: usize = text.split(' ').next().unwrap().parse().unwrap();
        assert!((16 * 1210..=16 * 1250).contains(&n), "{n}");
        assert_eq!((e.stats.started, e.stats.used, e.stats.discarded), (1, 1, 0));
        assert_eq!(stt.calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn talking_again_discards_it() {
        let stt = Arc::new(Counting {
            calls: AtomicU32::new(0),
            delay: Duration::from_millis(1),
        });
        let mut e = EarlyTranscriber::new(stt, 16000);
        let mut audio = speech(600);
        audio.extend(tone(300, 0.0));
        audio.extend(tone(200, 0.004)); // a soft last word: under the voice threshold
        let rec = feed_all(&mut e, &audio);
        assert!(e.stats.discarded >= 1);
        // The recording ended right on the soft word: nothing valid to use.
        assert!(e.take(Duration::from_secs(1)).is_none());
        assert!(!rec.is_empty());
    }

    #[test]
    fn modes() {
        let local = Counting {
            calls: AtomicU32::new(0),
            delay: Duration::ZERO,
        };
        assert!(EarlyMode::parse(None).unwrap().enabled_for(&local));
        assert!(!EarlyMode::parse(Some("off")).unwrap().enabled_for(&local));
        assert!(EarlyMode::parse(Some("bad")).is_err());
    }
}
