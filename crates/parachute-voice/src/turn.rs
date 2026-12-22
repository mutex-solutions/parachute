//! When is the user's turn over? Settings, presets and the decision.
//!
//! The energy detector in [`crate::vad`] knows only "silent for N ms". A fixed N is
//! always wrong for somebody: short cuts people off in the middle of a sentence,
//! long makes every request feel slow. The [`Endpointer`] keeps three silences and
//! picks one for each pause from what it knows about the words so far:
//!
//! | The request so far sounds | Silence that ends the turn | Setting |
//! |---|---|---|
//! | finished ("Open the settings app.") | short | `min_silence_ms` |
//! | unknown | normal | `silence_ms` |
//! | unfinished ("search for", "… and") | long | `max_silence_ms` |
//!
//! The judgement ([`Sense`]) comes from the transcript of the pause (early
//! speech-to-text plus [`crate::semantic`]) and, when one is plugged in, from an
//! audio model behind [`TurnModel`]. Neither is needed: without them every pause
//! uses `silence_ms`, which is the old behaviour.
//!
//! Settings come from a lookup (the environment, or a config file that maps to the
//! same keys):
//!
//! | Key | Meaning | Default |
//! |---|---|---|
//! | `PARACHUTE_TURN` | Preset: `patient`, `normal` or `fast` | `normal` |
//! | `PARACHUTE_TURN_SILENCE_MS` | Silence that ends a turn when nothing is known | preset |
//! | `PARACHUTE_TURN_MIN_SILENCE_MS` | ... when the request sounds finished | preset |
//! | `PARACHUTE_TURN_MAX_SILENCE_MS` | ... when it sounds unfinished | preset |
//! | `PARACHUTE_TURN_SMART` | `auto`, `text`, `model` or `off` | `auto` |
//! | `PARACHUTE_TURN_SENSITIVITY_DB` | Quietest level that counts as voice, dBFS (-70..-10) | `-45` |
//! | `PARACHUTE_TURN_MARGIN_DB` | ... and how far above the room's noise it must be, dB | `12` |
//! | `PARACHUTE_TURN_MAX_S` | Longest single request, seconds | `30` |
//! | `PARACHUTE_TURN_PRE_ROLL_MS` | Audio kept from before the first word | `400` |

pub use crate::semantic::Sense;
use crate::stt::{Lookup, get};
use crate::vad::{EndReason, Vad, VadConfig, VadEvent};
use anyhow::{Context, Result, bail};

/// A named set of silences.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    /// For people who pause to think: waits longest.
    Patient,
    Normal,
    /// Ends as soon as it can; a pause in mid-sentence is more likely to cut.
    Fast,
}

impl Preset {
    pub fn parse(s: &str) -> Result<Self> {
        match s.trim().to_lowercase().as_str() {
            "patient" | "slow" | "relaxed" => Ok(Self::Patient),
            "normal" | "default" | "" => Ok(Self::Normal),
            "fast" | "eager" | "quick" => Ok(Self::Fast),
            other => bail!("PARACHUTE_TURN must be patient, normal or fast (got {other:?})"),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Patient => "patient",
            Self::Normal => "normal",
            Self::Fast => "fast",
        }
    }

    /// (min, normal, max) silence in milliseconds.
    pub fn silences(self) -> (u32, u32, u32) {
        match self {
            Self::Patient => (600, 1000, 2500),
            Self::Normal => (350, 600, 1600),
            Self::Fast => (250, 400, 1000),
        }
    }
}

/// Where the judgement of a pause comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Smart {
    /// Fixed silence only.
    Off,
    /// The words: early transcript + [`crate::semantic::completeness`].
    Text,
    /// The audio model only.
    Model,
    /// Both when available: unfinished words always wait; otherwise the model, else the words.
    Auto,
}

impl Smart {
    pub fn parse(s: &str) -> Result<Self> {
        match s.trim().to_lowercase().as_str() {
            "off" | "0" | "false" | "no" => Ok(Self::Off),
            "text" | "words" => Ok(Self::Text),
            "model" | "audio" => Ok(Self::Model),
            "auto" | "on" | "1" | "true" | "" => Ok(Self::Auto),
            other => bail!("PARACHUTE_TURN_SMART must be auto, text, model or off (got {other:?})"),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Text => "text",
            Self::Model => "model",
            Self::Auto => "auto",
        }
    }

    pub fn uses_text(self) -> bool {
        matches!(self, Self::Text | Self::Auto)
    }

    pub fn uses_model(self) -> bool {
        matches!(self, Self::Model | Self::Auto)
    }
}

/// Turn detection settings. See the module documentation for the keys.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TurnConfig {
    pub preset: Preset,
    pub min_silence_ms: u32,
    pub silence_ms: u32,
    pub max_silence_ms: u32,
    pub smart: Smart,
    /// Quietest level that counts as voice, dBFS.
    pub sensitivity_db: f32,
    /// Voice must also be this far above the noise floor.
    pub margin_db: f32,
    pub max_utterance_s: f32,
    pub pre_roll_ms: u32,
    /// While a judgement of the current pause is still being computed, the normal
    /// silence is stretched by up to this much to wait for it.
    pub hold_ms: u32,
    /// Silence after which the pause is judged (early transcript, model).
    pub probe_ms: u32,
    /// An audio model's probability at or above this means "finished".
    pub model_threshold: f32,
}

impl TurnConfig {
    pub fn preset(preset: Preset) -> Self {
        let (min_silence_ms, silence_ms, max_silence_ms) = preset.silences();
        Self {
            preset,
            min_silence_ms,
            silence_ms,
            max_silence_ms,
            smart: Smart::Auto,
            sensitivity_db: -45.0,
            margin_db: 12.0,
            max_utterance_s: 30.0,
            pre_roll_ms: 400,
            hold_ms: 300,
            probe_ms: 200,
            model_threshold: 0.5,
        }
    }

    /// Fixed silence, no judgement: what `parachute listen` did before presets.
    pub fn fixed(silence_ms: u32) -> Self {
        Self {
            smart: Smart::Off,
            min_silence_ms: silence_ms,
            silence_ms,
            max_silence_ms: silence_ms,
            ..Self::preset(Preset::Normal)
        }
    }

    /// Read the settings; raw values override the preset. Values out of range are errors,
    /// so a typo in a config file is reported instead of silently ignored.
    pub fn from_lookup(lookup: Lookup) -> Result<Self> {
        let preset = match get(lookup, "PARACHUTE_TURN") {
            Some(p) => Preset::parse(&p)?,
            None => Preset::Normal,
        };
        let mut c = Self::preset(preset);
        let num = |key: &str, lo: f32, hi: f32| -> Result<Option<f32>> {
            let Some(v) = get(lookup, key) else {
                return Ok(None);
            };
            let n: f32 = v
                .parse()
                .with_context(|| format!("{key} must be a number (got {v:?})"))?;
            if !(lo..=hi).contains(&n) {
                bail!("{key} must be between {lo} and {hi} (got {n})");
            }
            Ok(Some(n))
        };
        if let Some(v) = num("PARACHUTE_TURN_SILENCE_MS", 100.0, 20_000.0)? {
            c.silence_ms = v as u32;
            // A raw silence moves the other two with it unless they are set too.
            c.min_silence_ms = c.min_silence_ms.min(c.silence_ms);
            c.max_silence_ms = c.max_silence_ms.max(c.silence_ms);
        }
        if let Some(v) = num("PARACHUTE_TURN_MIN_SILENCE_MS", 100.0, 20_000.0)? {
            c.min_silence_ms = v as u32;
        }
        if let Some(v) = num("PARACHUTE_TURN_MAX_SILENCE_MS", 100.0, 20_000.0)? {
            c.max_silence_ms = v as u32;
        }
        if c.min_silence_ms > c.silence_ms || c.silence_ms > c.max_silence_ms {
            bail!(
                "turn silences must be ordered min <= normal <= max (got {} / {} / {} ms)",
                c.min_silence_ms,
                c.silence_ms,
                c.max_silence_ms
            );
        }
        if let Some(s) = get(lookup, "PARACHUTE_TURN_SMART") {
            c.smart = Smart::parse(&s)?;
        }
        if let Some(v) = num("PARACHUTE_TURN_SENSITIVITY_DB", -70.0, -10.0)? {
            c.sensitivity_db = v;
        }
        if let Some(v) = num("PARACHUTE_TURN_MARGIN_DB", 3.0, 40.0)? {
            c.margin_db = v;
        }
        if let Some(v) = num("PARACHUTE_TURN_MAX_S", 2.0, 300.0)? {
            c.max_utterance_s = v;
        }
        if let Some(v) = num("PARACHUTE_TURN_PRE_ROLL_MS", 0.0, 2000.0)? {
            c.pre_roll_ms = v as u32;
        }
        if let Some(v) = num("PARACHUTE_TURN_MODEL_THRESHOLD", 0.05, 0.95)? {
            c.model_threshold = v;
        }
        Ok(c)
    }

    /// [`from_lookup`](Self::from_lookup) on the process environment.
    pub fn from_env() -> Result<Self> {
        Self::from_lookup(&crate::stt::env)
    }

    /// One line for logs: the values in force.
    pub fn describe(&self) -> String {
        format!(
            "turn {} (silence {}/{}/{} ms, smart {}, voice above {} dBFS)",
            self.preset.name(),
            self.min_silence_ms,
            self.silence_ms,
            self.max_silence_ms,
            self.smart.name(),
            self.sensitivity_db
        )
    }

    /// The longest silence a turn may last.
    fn ceiling_ms(&self) -> u32 {
        if self.smart == Smart::Off {
            self.silence_ms
        } else {
            self.max_silence_ms
        }
    }

    pub fn vad(&self) -> VadConfig {
        VadConfig {
            margin_db: self.margin_db,
            min_db: self.sensitivity_db,
            hangover_ms: self.ceiling_ms(),
            max_utterance_s: self.max_utterance_s,
            pre_roll_ms: self.pre_roll_ms,
            ..VadConfig::default()
        }
    }
}

impl Default for TurnConfig {
    fn default() -> Self {
        Self::preset(Preset::Normal)
    }
}

/// An audio model that hears whether a turn has ended (for example Pipecat's
/// smart-turn). Called on a worker thread with the last seconds of the recording.
pub trait TurnModel: Send + Sync {
    fn name(&self) -> &str;
    /// Probability (0..1) that the speaker has finished, for mono PCM at `rate`.
    fn complete_probability(&self, pcm: &[i16], rate: u32) -> Result<f32>;
}

/// What the endpointer found in a chunk. Offsets count samples since the stream start.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TurnEvent {
    Start {
        at: u64,
    },
    End {
        at: u64,
        reason: EndReason,
        /// The judgement in force when the turn closed.
        sense: Sense,
        /// Silence the turn closed after.
        silence_ms: u32,
    },
}

/// The VAD plus the choice of silence. Pure: time is counted in samples, so tests
/// and benchmarks drive it without a clock.
#[derive(Debug, Clone)]
pub struct Endpointer {
    cfg: TurnConfig,
    vad: Vad,
    text: Option<(u64, Sense)>,
    model: Option<(u64, f32)>,
    pending_text: Option<u64>,
    pending_model: Option<u64>,
    /// The last pause the model was asked about, whether or not it answered.
    asked_model: Option<u64>,
}

impl Endpointer {
    pub fn new(cfg: TurnConfig) -> Self {
        // The choice of silence is made here, with its reason; the detector's own
        // limit is only a backstop behind it.
        let mut vad = cfg.vad();
        vad.hangover_ms += 2 * crate::vad::WINDOW_MS;
        Self {
            cfg,
            vad: Vad::new(vad),
            text: None,
            model: None,
            pending_text: None,
            pending_model: None,
            asked_model: None,
        }
    }

    /// Start from a noise floor learned in an earlier recording.
    pub fn set_noise(&mut self, db: f32) {
        self.vad.set_noise(db);
    }

    /// Sample offset where the voice of the open turn began.
    pub fn onset(&self) -> u64 {
        self.vad.onset
    }

    /// Where each voiced window began, since the last call.
    pub fn take_voiced(&mut self) -> Vec<u64> {
        self.vad.take_voiced()
    }

    pub fn config(&self) -> &TurnConfig {
        &self.cfg
    }

    pub fn is_active(&self) -> bool {
        self.vad.is_active()
    }

    /// Sample offset just after the last voiced window of the open turn.
    pub fn last_voiced(&self) -> u64 {
        self.vad.last_voiced
    }

    pub fn silent_ms(&self) -> u32 {
        self.vad.silent_ms()
    }

    /// The room's noise floor, dBFS.
    pub fn noise_db(&self) -> f32 {
        self.vad.noise_db
    }

    /// The pause the speaker is in now: its identity is where the voice stopped.
    /// `None` while they talk or before they start.
    pub fn pause(&self) -> Option<u64> {
        (self.vad.is_active() && self.vad.silent_ms() > 0).then_some(self.vad.last_voiced)
    }

    /// The pause, once it is long enough to be worth judging.
    pub fn probe(&self) -> Option<u64> {
        self.pause().filter(|_| self.vad.silent_ms() >= self.cfg.probe_ms)
    }

    /// A judgement of `pause` from the words is on its way.
    pub fn expect_text(&mut self, pause: u64) {
        self.pending_text = Some(pause);
    }

    /// A judgement of `pause` from the audio model is on its way.
    pub fn expect_model(&mut self, pause: u64) {
        self.pending_model = Some(pause);
        self.asked_model = Some(pause);
    }

    /// The words judged so far do not cover what was heard, and no others are coming.
    pub fn forget_text(&mut self) {
        self.text = None;
        self.pending_text = None;
    }

    /// The words up to `pause` were judged.
    pub fn note_text(&mut self, pause: u64, sense: Sense) {
        self.text = Some((pause, sense));
        if self.pending_text == Some(pause) {
            self.pending_text = None;
        }
    }

    /// The audio model judged `pause`: `p` is the probability the turn is over.
    /// `None`: the model failed; stop waiting for it.
    pub fn note_model(&mut self, pause: u64, p: Option<f32>) {
        if let Some(p) = p {
            self.model = Some((pause, p));
        }
        if self.pending_model == Some(pause) {
            self.pending_model = None;
        }
    }

    /// Whether the model was already asked about `pause`.
    pub fn model_asked(&self, pause: u64) -> bool {
        self.asked_model == Some(pause)
    }

    /// The judgement of the current pause.
    pub fn sense(&self) -> Sense {
        let Some(pause) = self.pause() else {
            return Sense::Unknown;
        };
        let text = self
            .text
            .filter(|(p, _)| *p == pause && self.cfg.smart.uses_text())
            .map(|(_, s)| s);
        let model = self
            .model
            .filter(|(p, _)| *p == pause && self.cfg.smart.uses_model())
            .map(|(_, p)| {
                if p >= self.cfg.model_threshold {
                    Sense::Complete
                } else {
                    Sense::Incomplete
                }
            });
        let text_coming = self.cfg.smart.uses_text() && self.pending_text == Some(pause);
        match (text, model) {
            // Words that cannot end a request outweigh how it sounded.
            (Some(Sense::Incomplete), _) => Sense::Incomplete,
            // Finished words, unfinished sound: no shortcut either way.
            (Some(Sense::Complete), Some(Sense::Incomplete)) => Sense::Unknown,
            (Some(Sense::Complete), _) => Sense::Complete,
            // Words that say nothing: the sound may ask for patience, but a
            // finished sound alone is no reason to hurry.
            (Some(Sense::Unknown), Some(Sense::Incomplete)) => Sense::Incomplete,
            (Some(Sense::Unknown), _) => Sense::Unknown,
            // No words (yet): wait for them if they are coming, else the sound decides.
            (None, Some(Sense::Complete)) if text_coming => Sense::Unknown,
            (None, Some(m)) => m,
            (None, None) => Sense::Unknown,
        }
    }

    fn pending(&self) -> bool {
        let p = self.pause();
        p.is_some()
            && ((self.cfg.smart.uses_text() && self.pending_text == p)
                || (self.cfg.smart.uses_model() && self.pending_model == p))
    }

    /// The silence that closes the current pause.
    pub fn limit_ms(&self) -> u32 {
        if self.cfg.smart == Smart::Off {
            return self.cfg.silence_ms;
        }
        match self.sense() {
            Sense::Complete => self.cfg.min_silence_ms,
            Sense::Incomplete => self.cfg.max_silence_ms,
            Sense::Unknown if self.pending() => {
                (self.cfg.silence_ms + self.cfg.hold_ms).min(self.cfg.max_silence_ms)
            }
            Sense::Unknown => self.cfg.silence_ms,
        }
    }

    /// Feed samples in order; returns what happened in them.
    pub fn feed(&mut self, pcm: &[i16]) -> Vec<TurnEvent> {
        let mut out = Vec::new();
        // Window by window, so the decision does not depend on the chunk size.
        let step = (self.cfg.vad().rate * crate::vad::WINDOW_MS / 1000).max(1) as usize;
        for part in pcm.chunks(step) {
            let before = (self.sense(), self.vad.silent_ms());
            for ev in self.vad.feed(part) {
                match ev {
                    VadEvent::Start { at } => {
                        self.text = None;
                        self.model = None;
                        self.pending_text = None;
                        self.pending_model = None;
                        self.asked_model = None;
                        out.push(TurnEvent::Start { at });
                    }
                    VadEvent::End { at, reason, .. } => out.push(TurnEvent::End {
                        at,
                        reason,
                        sense: before.0,
                        silence_ms: before.1,
                    }),
                }
            }
            if self.vad.is_active() && self.vad.silent_ms() >= self.limit_ms() {
                let (sense, silence_ms) = (self.sense(), self.vad.silent_ms());
                self.vad.close();
                out.push(TurnEvent::End {
                    at: self.vad.total(),
                    reason: EndReason::Silence,
                    sense,
                    silence_ms,
                });
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vad::tests::{speech, tone};
    use std::collections::HashMap;

    fn lookup(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let m: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |k: &str| m.get(k).cloned()
    }

    /// Speech, then silence; the judgement `sense` arrives `after_ms` into the pause.
    /// Returns the silence the turn closed after.
    fn closes_after(cfg: TurnConfig, sense: Option<(Sense, u32)>) -> u32 {
        let mut ep = Endpointer::new(cfg);
        let mut audio = speech(960);
        audio.extend(tone(4000, 0.0));
        for c in audio.chunks(320) {
            if let Some((s, after)) = sense
                && let Some(p) = ep.pause()
            {
                if ep.silent_ms() >= after {
                    ep.note_text(p, s);
                } else {
                    ep.expect_text(p);
                }
            }
            for ev in ep.feed(c) {
                if let TurnEvent::End { silence_ms, .. } = ev {
                    return silence_ms;
                }
            }
        }
        panic!("never closed");
    }

    #[test]
    fn the_judgement_picks_the_silence() {
        let cfg = TurnConfig::preset(Preset::Normal);
        let near = |got: u32, want: u32| assert!((want..want + 60).contains(&got), "{got} vs {want}");
        near(closes_after(cfg, None), cfg.silence_ms);
        near(
            closes_after(cfg, Some((Sense::Complete, 250))),
            cfg.min_silence_ms,
        );
        near(
            closes_after(cfg, Some((Sense::Incomplete, 250))),
            cfg.max_silence_ms,
        );
        // A judgement that arrives late still counts while the hold lasts ...
        near(
            closes_after(cfg, Some((Sense::Incomplete, cfg.silence_ms + 150))),
            cfg.max_silence_ms,
        );
        // ... and a pending one that never arrives costs only the hold.
        near(
            closes_after(cfg, Some((Sense::Incomplete, 60_000))),
            cfg.silence_ms + cfg.hold_ms,
        );
        // Unknown words change nothing.
        near(closes_after(cfg, Some((Sense::Unknown, 250))), cfg.silence_ms);
        // Smart off ignores every judgement.
        let off = TurnConfig {
            smart: Smart::Off,
            ..cfg
        };
        near(closes_after(off, Some((Sense::Incomplete, 250))), cfg.silence_ms);
    }

    #[test]
    fn a_judgement_of_an_earlier_pause_does_not_carry_over() {
        let cfg = TurnConfig::preset(Preset::Normal);
        let mut ep = Endpointer::new(cfg);
        let mut audio = speech(600);
        audio.extend(tone(450, 0.0));
        audio.extend(speech(600));
        audio.extend(tone(3000, 0.0));
        let mut judged = false;
        let mut end = None;
        for c in audio.chunks(320) {
            if !judged && let Some(p) = ep.probe() {
                ep.note_text(p, Sense::Incomplete);
                judged = true;
            }
            for ev in ep.feed(c) {
                if let TurnEvent::End { silence_ms, at, .. } = ev {
                    end = Some((silence_ms, at));
                }
            }
        }
        let (silence, at) = end.expect("closed");
        // The first pause was held open; the second closed at the normal silence.
        assert!(at > 16 * (600 + 450 + 600), "{at}");
        assert!(
            (cfg.silence_ms..cfg.silence_ms + 60).contains(&silence),
            "{silence}"
        );
    }

    #[test]
    fn model_and_words_combine() {
        let cfg = TurnConfig::preset(Preset::Normal);
        let mut ep = Endpointer::new(cfg);
        let mut audio = speech(600);
        audio.extend(tone(240, 0.0));
        for c in audio.chunks(320) {
            ep.feed(c);
        }
        let p = ep.pause().expect("in a pause");
        assert_eq!(ep.sense(), Sense::Unknown);
        ep.note_model(p, Some(0.9));
        assert_eq!(ep.sense(), Sense::Complete);
        ep.note_text(p, Sense::Incomplete);
        assert_eq!(ep.sense(), Sense::Incomplete);
        ep.note_text(p, Sense::Complete);
        ep.note_model(p, Some(0.1));
        assert_eq!(ep.sense(), Sense::Unknown);
        ep.note_text(p, Sense::Unknown);
        assert_eq!(ep.sense(), Sense::Incomplete);
        // A finished sound alone does not hurry words that say nothing ...
        ep.note_model(p, Some(0.9));
        assert_eq!(ep.sense(), Sense::Unknown);
        // ... and with both finished, the turn can close early.
        ep.note_text(p, Sense::Complete);
        assert_eq!(ep.sense(), Sense::Complete);
    }

    #[test]
    fn a_turn_ends_with_its_real_reason_and_never_after_the_longest_silence() {
        let cfg = TurnConfig::preset(Preset::Normal);
        let run = |cfg: TurnConfig, audio: Vec<i16>, judge: &dyn Fn(&mut Endpointer, u64)| {
            let mut ep = Endpointer::new(cfg);
            for c in audio.chunks(320) {
                if let Some(p) = ep.probe() {
                    judge(&mut ep, p);
                }
                for ev in ep.feed(c) {
                    if let TurnEvent::End {
                        sense,
                        silence_ms,
                        reason,
                        ..
                    } = ev
                    {
                        return (reason, sense, silence_ms);
                    }
                }
            }
            panic!("never closed");
        };
        let pause = [speech(960), tone(3000, 0.0)].concat();
        let (_, sense, ms) = run(cfg, pause.clone(), &|ep, p| ep.note_text(p, Sense::Incomplete));
        assert_eq!(sense, Sense::Incomplete);
        assert!((1590..=1650).contains(&ms), "{ms}");
        // Waiting for the words does not stretch it past the longest silence either.
        let short = TurnConfig {
            max_silence_ms: 600,
            ..cfg
        };
        let (_, _, ms) = run(short, pause, &|ep, p| ep.expect_text(p));
        assert!((600..=630).contains(&ms), "{ms}");
        // A turn cut at its longest had no silence.
        let cut = TurnConfig {
            max_utterance_s: 2.0,
            ..cfg
        };
        let (reason, _, ms) = run(cut, speech(4000), &|_, _| {});
        assert_eq!((reason, ms), (EndReason::MaxLength, 0));
    }

    #[test]
    fn a_failed_model_is_asked_once_per_pause() {
        let mut ep = Endpointer::new(TurnConfig::preset(Preset::Normal));
        ep.feed(&[speech(600), tone(300, 0.0)].concat());
        let p = ep.probe().expect("in a pause");
        assert!(!ep.model_asked(p));
        ep.expect_model(p);
        ep.note_model(p, None);
        assert!(ep.model_asked(p));
        assert_eq!(ep.limit_ms(), ep.config().silence_ms);
    }

    #[test]
    fn every_silence_the_settings_accept_can_be_used() {
        for v in ["100", "12000", "20000"] {
            let c = TurnConfig::from_lookup(&lookup(&[("PARACHUTE_TURN_SILENCE_MS", v)]));
            assert!(c.is_ok(), "{v}: {c:?}");
        }
    }

    #[test]
    fn presets_and_raw_values() {
        let c = TurnConfig::from_lookup(&lookup(&[])).unwrap();
        assert_eq!(c, TurnConfig::preset(Preset::Normal));
        let c = TurnConfig::from_lookup(&lookup(&[("PARACHUTE_TURN", "Patient")])).unwrap();
        assert_eq!(c.silence_ms, Preset::Patient.silences().1);
        let c = TurnConfig::from_lookup(&lookup(&[
            ("PARACHUTE_TURN", "fast"),
            ("PARACHUTE_TURN_SILENCE_MS", "2000"),
            ("PARACHUTE_TURN_SENSITIVITY_DB", "-50"),
            ("PARACHUTE_TURN_SMART", "off"),
            ("PARACHUTE_TURN_MAX_S", "12"),
        ]))
        .unwrap();
        assert_eq!(
            (c.min_silence_ms, c.silence_ms, c.max_silence_ms),
            (250, 2000, 2000)
        );
        assert_eq!(c.smart, Smart::Off);
        assert_eq!(c.vad().min_db, -50.0);
        assert_eq!(c.vad().hangover_ms, 2000);
        assert_eq!(c.vad().max_utterance_s, 12.0);
        for bad in [
            ("PARACHUTE_TURN", "sloth"),
            ("PARACHUTE_TURN_SILENCE_MS", "soon"),
            ("PARACHUTE_TURN_SILENCE_MS", "5"),
            ("PARACHUTE_TURN_MIN_SILENCE_MS", "5000"),
            ("PARACHUTE_TURN_SMART", "maybe"),
        ] {
            assert!(TurnConfig::from_lookup(&lookup(&[bad])).is_err(), "{bad:?}");
        }
    }
}
