// SPDX-License-Identifier: MIT
// Ported to Rust from freefall 67d3757, src/freefall/audio/vad.py (EnergyVAD),
// Copyright (c) 2026 Freefall contributors. Changed: decisions are made on fixed
// 30 ms windows whatever chunk size the caller feeds; events carry sample offsets;
// the noise floor starts from the first window instead of a fixed -60 dBFS; the
// caller can read the running silence and close the utterance itself; an utterance
// that was nothing but one steady level is closed as noise.
// See NOTICE at the repository root.

//! Energy voice-activity detection with an adaptive noise floor and a hangover.
//!
//! The utterance ends after `hangover_ms` of silence. A steady sound below the
//! speech level (a fan or a hum close to the mic) is not silence to an energy
//! gate, so on its own it would keep the utterance open until `max_utterance_s`.
//! Noise escape: once the sound after the speech has stayed at least
//! `noise_escape_db` under its loudest part and within `noise_steady_db` of one
//! level for `noise_escape_ms`, the utterance ends anyway. Speech rises and falls
//! by more than that from syllable to syllable, so it is never taken for noise.
//! The same goes for an utterance that a fan opened: a sound within `noise_flat_db`
//! of one level for `noise_flat_ms` from its start was never speech.
//!
//! Freefall measured shorter hangovers and dropped them: under 500 ms they cut
//! off words said after a short pause. Its numbers: endpoint 520-540 ms after
//! speech on clean audio, 0/30 early cut-offs.

use crate::pcm::rms_dbfs;

/// Window the decisions are made on.
pub const WINDOW_MS: u32 = 30;

/// Tunables. The defaults are freefall's measured values.
#[derive(Debug, Clone, Copy)]
pub struct VadConfig {
    pub rate: u32,
    /// Speech must be this far above the noise floor ...
    pub margin_db: f32,
    /// ... and above this absolute level.
    pub min_db: f32,
    /// Voice needed to open an utterance.
    pub start_ms: u32,
    /// Silence needed to close it.
    pub hangover_ms: u32,
    /// Steady quiet sound this long after speech closes it too (0: off).
    pub noise_escape_ms: u32,
    pub noise_escape_db: f32,
    pub noise_steady_db: f32,
    /// An utterance that stays within this many dB for this long is noise.
    pub noise_flat_db: f32,
    pub noise_flat_ms: u32,
    pub max_utterance_s: f32,
    /// Audio kept from before the voice that opened the utterance, so the first
    /// sound of the first word is in the recording.
    pub pre_roll_ms: u32,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self {
            rate: crate::pcm::RATE,
            margin_db: 12.0,
            min_db: -45.0,
            start_ms: 90,
            hangover_ms: 500,
            noise_escape_ms: 750,
            noise_escape_db: 10.0,
            noise_steady_db: 6.0,
            noise_flat_db: 4.0,
            noise_flat_ms: 1500,
            max_utterance_s: 20.0,
            pre_roll_ms: 300,
        }
    }
}

/// Why an utterance closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndReason {
    Silence,
    SteadyNoise,
    MaxLength,
    /// There was no speech in it at all, only a steady sound.
    OnlyNoise,
}

/// What a [`Vad::feed`] call found. Offsets count samples since the stream start.
#[derive(Debug, Clone, PartialEq)]
pub enum VadEvent {
    Start {
        at: u64,
    },
    End {
        at: u64,
        reason: EndReason,
        pcm: Vec<i16>,
    },
}

/// One stream's detector. Feed it every sample in order.
#[derive(Debug, Clone)]
pub struct Vad {
    cfg: VadConfig,
    /// The adaptive noise floor, dBFS.
    pub noise_db: f32,
    voiced: u64,
    silent: u64,
    steady: u64,
    steady_lo: f32,
    steady_hi: f32,
    peak_db: f32,
    active: bool,
    buf: Vec<i16>,
    pre: std::collections::VecDeque<Vec<i16>>,
    total: u64,
    rest: Vec<i16>,
    /// Sample offset just after the last voiced window of the open utterance.
    pub last_voiced: u64,
    /// Sample offset of the first voiced window of the utterance (or of the voice
    /// that may open one). `Start` comes `start_ms` later.
    pub onset: u64,
    /// Where each voiced window began, until [`take_voiced`](Self::take_voiced);
    /// `maybe` holds those that have not opened an utterance yet.
    voiced_at: Vec<u64>,
    maybe: Vec<u64>,
    /// The quietest and loudest window since the onset.
    lo_db: f32,
    hi_db: f32,
    seeded: bool,
}

/// The floor a stream starts from is at most this far under the voice level, so that
/// quiet speech in the very first window is not taken for the room.
const SEED_BELOW_DB: f32 = 8.0;

impl Vad {
    pub fn new(cfg: VadConfig) -> Self {
        Self {
            cfg,
            noise_db: -60.0,
            voiced: 0,
            silent: 0,
            steady: 0,
            steady_lo: 0.0,
            steady_hi: 0.0,
            peak_db: -120.0,
            active: false,
            buf: Vec::new(),
            pre: Default::default(),
            total: 0,
            rest: Vec::new(),
            last_voiced: 0,
            onset: 0,
            voiced_at: Vec::new(),
            maybe: Vec::new(),
            lo_db: 0.0,
            hi_db: 0.0,
            seeded: false,
        }
    }

    /// Start from a noise floor learned before, instead of from the first window.
    pub fn set_noise(&mut self, db: f32) {
        self.noise_db = db;
        self.seeded = true;
    }

    /// The offsets where voiced windows of utterances began, since the last call.
    pub fn take_voiced(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.voiced_at)
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    /// How long the open utterance has been silent, in milliseconds (0 when closed
    /// or while voice is heard).
    pub fn silent_ms(&self) -> u32 {
        if !self.active {
            return 0;
        }
        (self.silent * 1000 / u64::from(self.cfg.rate.max(1))) as u32
    }

    /// Samples fed so far.
    pub fn total(&self) -> u64 {
        self.total
    }

    /// Close the open utterance now, as the caller decided it ended. Returns its
    /// audio; `None` when no utterance is open.
    pub fn close(&mut self) -> Option<Vec<i16>> {
        if !self.active {
            return None;
        }
        self.active = false;
        self.voiced = 0;
        self.silent = 0;
        self.steady = 0;
        self.peak_db = -120.0;
        self.pre.clear();
        Some(std::mem::take(&mut self.buf))
    }

    fn window(&self) -> usize {
        (self.cfg.rate * WINDOW_MS / 1000).max(1) as usize
    }

    fn ms_to_samples(&self, ms: u32) -> u64 {
        u64::from(ms) * u64::from(self.cfg.rate) / 1000
    }

    /// Process `pcm`; whole windows are judged now, a partial one waits for more.
    pub fn feed(&mut self, pcm: &[i16]) -> Vec<VadEvent> {
        self.rest.extend_from_slice(pcm);
        let step = self.window();
        let mut out = Vec::new();
        let whole = self.rest.len() - self.rest.len() % step;
        let data: Vec<i16> = self.rest.drain(..whole).collect();
        for w in data.chunks(step) {
            if let Some(e) = self.feed_window(w) {
                out.push(e);
            }
        }
        out
    }

    fn feed_window(&mut self, w: &[i16]) -> Option<VadEvent> {
        let n = w.len() as u64;
        self.total += n;
        let db = rms_dbfs(w);
        if !self.seeded {
            self.seeded = true;
            // The room as it is when listening starts. A fixed start would take a
            // second to learn a noisy room, and until then take its noise for voice.
            // Capped under the voice level, in case the first window is already speech.
            self.noise_db = db.clamp(-70.0, (self.cfg.min_db - SEED_BELOW_DB).max(-70.0));
        }
        let voiced = db > self.cfg.min_db.max(self.noise_db + self.cfg.margin_db);
        if !voiced && !self.active {
            self.noise_db = 0.95 * self.noise_db + 0.05 * db;
        }
        if !self.active {
            self.pre.push_back(w.to_vec());
            // The voice that opens the utterance is kept on top of the pre-roll.
            let keep = (self.cfg.pre_roll_ms.div_ceil(WINDOW_MS) + self.cfg.start_ms.div_ceil(WINDOW_MS))
                .max(1) as usize;
            while self.pre.len() > keep {
                self.pre.pop_front();
            }
            if voiced {
                if self.voiced == 0 {
                    self.onset = self.total - n;
                    self.maybe.clear();
                    (self.lo_db, self.hi_db) = (db, db);
                }
                self.maybe.push(self.total - n);
                (self.lo_db, self.hi_db) = (self.lo_db.min(db), self.hi_db.max(db));
            }
            self.voiced = if voiced { self.voiced + n } else { 0 };
            self.peak_db = if voiced { self.peak_db.max(db) } else { -120.0 };
            if self.voiced >= self.ms_to_samples(self.cfg.start_ms) {
                self.active = true;
                self.voiced_at.append(&mut self.maybe);
                self.silent = 0;
                self.steady = 0;
                self.buf = self.pre.drain(..).flatten().collect();
                self.last_voiced = self.total;
                return Some(VadEvent::Start { at: self.total });
            }
            return None;
        }
        self.buf.extend_from_slice(w);
        if voiced {
            self.peak_db = self.peak_db.max(db);
            self.silent = 0;
            self.last_voiced = self.total;
            self.voiced_at.push(self.total - n);
        } else {
            self.silent += n;
        }
        self.track_steady(db, voiced, n);
        (self.lo_db, self.hi_db) = (self.lo_db.min(db), self.hi_db.max(db));
        let escaped =
            self.cfg.noise_escape_ms > 0 && self.steady >= self.ms_to_samples(self.cfg.noise_escape_ms);
        if escaped {
            // That steady sound is the room now: the next request has to rise above it.
            self.noise_db = self.noise_db.max(self.steady_hi);
        }
        let since_onset = self.total - self.onset;
        let only_noise = self.cfg.noise_flat_ms > 0
            && since_onset >= self.ms_to_samples(self.cfg.noise_flat_ms)
            && self.hi_db - self.lo_db <= self.cfg.noise_flat_db;
        if only_noise {
            self.noise_db = self.noise_db.max(self.hi_db);
        }
        let too_long = since_onset as f32 / self.cfg.rate as f32 >= self.cfg.max_utterance_s;
        let reason = if self.silent >= self.ms_to_samples(self.cfg.hangover_ms) {
            EndReason::Silence
        } else if escaped {
            EndReason::SteadyNoise
        } else if only_noise {
            EndReason::OnlyNoise
        } else if too_long {
            EndReason::MaxLength
        } else {
            return None;
        };
        self.active = false;
        self.voiced = 0;
        self.peak_db = -120.0;
        self.pre.clear();
        Some(VadEvent::End {
            at: self.total,
            reason,
            pcm: std::mem::take(&mut self.buf),
        })
    }

    /// Track the run of quiet, steady sound. Silence neither extends nor breaks it:
    /// the hangover handles silence.
    fn track_steady(&mut self, db: f32, voiced: bool, n: u64) {
        if !voiced {
            return;
        }
        if db > self.peak_db - self.cfg.noise_escape_db {
            self.steady = 0; // speech-loud: not noise
            return;
        }
        let (lo, hi) = (self.steady_lo.min(db), self.steady_hi.max(db));
        if self.steady > 0 && hi - lo <= self.cfg.noise_steady_db {
            self.steady_lo = lo;
            self.steady_hi = hi;
            self.steady += n;
        } else {
            self.steady_lo = db;
            self.steady_hi = db;
            self.steady = n;
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A tone at `amp` (0..1 of full scale), `ms` long, at 16 kHz.
    pub fn tone(ms: u32, amp: f32) -> Vec<i16> {
        let n = 16 * ms as usize;
        (0..n)
            .map(|i| ((i as f32 * 0.07).sin() * amp * 32767.0) as i16)
            .collect()
    }

    /// Syllable-like speech: loud and soft parts alternating every 120 ms.
    pub fn speech(ms: u32) -> Vec<i16> {
        let mut out = Vec::new();
        let mut t = 0;
        let mut loud = true;
        while t < ms {
            out.extend(tone(120, if loud { 0.3 } else { 0.08 }));
            loud = !loud;
            t += 120;
        }
        out
    }

    fn run(vad: &mut Vad, pcm: &[i16], chunk: usize) -> Vec<VadEvent> {
        pcm.chunks(chunk).flat_map(|c| vad.feed(c)).collect()
    }

    #[test]
    fn opens_on_speech_and_closes_after_the_hangover() {
        let mut audio = tone(300, 0.0);
        audio.extend(speech(1200));
        audio.extend(tone(1000, 0.0));
        let mut vad = Vad::new(VadConfig::default());
        let events = run(&mut vad, &audio, 512);
        assert_eq!(events.len(), 2, "{events:?}");
        let VadEvent::Start { at: start } = events[0] else {
            panic!()
        };
        // 90 ms of voice opens it.
        assert!((start as i64 - 16 * 390).abs() <= 16 * 30, "{start}");
        let VadEvent::End { at, reason, ref pcm } = events[1] else {
            panic!()
        };
        assert_eq!(reason, EndReason::Silence);
        let speech_end = 16 * 1500;
        let after = (at as i64 - speech_end) / 16;
        assert!((500..=540).contains(&after), "ended {after} ms after speech");
        assert_eq!(vad.last_voiced as i64, speech_end - speech_end % 480);
        assert!(pcm.len() > 16 * 1200);
    }

    #[test]
    fn decisions_do_not_depend_on_chunk_size() {
        let mut audio = speech(900);
        audio.extend(tone(700, 0.0));
        let a = run(&mut Vad::new(VadConfig::default()), &audio, 37);
        let b = run(&mut Vad::new(VadConfig::default()), &audio, 4800);
        assert_eq!(a, b);
    }

    #[test]
    fn a_pause_shorter_than_the_hangover_keeps_the_utterance() {
        let mut audio = speech(600);
        audio.extend(tone(400, 0.0));
        audio.extend(speech(600));
        audio.extend(tone(700, 0.0));
        let events = run(&mut Vad::new(VadConfig::default()), &audio, 480);
        assert_eq!(events.len(), 2, "{events:?}");
    }

    #[test]
    fn steady_fan_after_speech_ends_by_noise_escape() {
        let mut audio = tone(300, 0.0);
        audio.extend(speech(900));
        audio.extend(tone(3000, 0.03)); // about -33 dBFS: voiced, 20 dB under the peak
        let events = run(&mut Vad::new(VadConfig::default()), &audio, 480);
        let Some(VadEvent::End { reason, at, .. }) = events.last() else {
            panic!("{events:?}")
        };
        assert_eq!(*reason, EndReason::SteadyNoise);
        let after = (*at as i64 - 16 * 1200) / 16;
        assert!(after < 1000, "{after}");
    }

    #[test]
    fn a_noisy_room_is_learned_from_the_first_window() {
        // Noise right at the voice level, there from the start: -45 dBFS, wobbling.
        let noise = |ms: u32, seed: u32| -> Vec<i16> {
            let mut x = seed;
            (0..16 * ms as usize)
                .map(|i| {
                    x = x.wrapping_mul(1664525).wrapping_add(1013904223);
                    let wobble = 1.0 + 0.3 * ((i / 480) as f32 * 1.7).sin();
                    ((x >> 16) as i16 as f32 / 32768.0 * 0.0097 * wobble * 32767.0) as i16
                })
                .collect()
        };
        let mut audio = noise(500, 1);
        let mix = |a: Vec<i16>, b: Vec<i16>| -> Vec<i16> {
            a.iter().zip(&b).map(|(x, y)| x.saturating_add(*y)).collect()
        };
        audio.extend(mix(speech(960), noise(960, 2)));
        audio.extend(noise(1500, 3));
        let events = run(&mut Vad::new(VadConfig::default()), &audio, 480);
        assert_eq!(events.len(), 2, "{events:?}");
        let VadEvent::Start { at } = events[0] else {
            panic!()
        };
        assert!(at >= 16 * 500, "the noise alone opened it at {at}");
        let VadEvent::End { at, reason, .. } = events[1] else {
            panic!()
        };
        assert_eq!(reason, EndReason::Silence);
        let after = (at as i64 - 16 * 1460) / 16;
        assert!((480..=560).contains(&after), "ended {after} ms after speech");
    }

    #[test]
    fn a_steady_sound_opens_at_most_one_utterance() {
        // White noise at -30 and -38 dBFS; the second after a digitally silent window.
        let noise = |ms: u32, db: f32| -> Vec<i16> {
            let amp = 10f32.powf(db / 20.0) * 3f32.sqrt() * 32767.0;
            let mut x = 12345u32;
            (0..16 * ms as usize)
                .map(|_| {
                    x = x.wrapping_mul(1664525).wrapping_add(1013904223);
                    (f32::from((x >> 16) as i16) / 32768.0 * amp) as i16
                })
                .collect()
        };
        for audio in [
            noise(65_000, -30.0),
            [vec![0; 480], noise(50_000, -38.0)].concat(),
        ] {
            let events = run(&mut Vad::new(VadConfig::default()), &audio, 480);
            assert!(events.len() <= 2, "{} events", events.len());
            for e in events {
                if let VadEvent::End { reason, at, .. } = e {
                    assert_eq!(reason, EndReason::OnlyNoise);
                    assert!(at < 16 * 1700, "{at}");
                }
            }
        }
    }

    #[test]
    fn silence_alone_never_opens() {
        let events = run(&mut Vad::new(VadConfig::default()), &tone(2000, 0.001), 480);
        assert!(events.is_empty());
    }
}
