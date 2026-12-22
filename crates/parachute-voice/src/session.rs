//! One ear for a whole session: the microphone stays open from the first request
//! to the last, and what is heard is routed by what Parachute is doing.
//!
//! The [`Ear`] runs [`hear`] in a loop on its own thread and never closes the
//! source between requests, so the first word of the next request is never
//! clipped and the user can speak at any time:
//!
//! | Mode | What a heard utterance does |
//! |---|---|
//! | [`Mode::Request`] | It is the next request: sent to the session. |
//! | [`Mode::Reply`] | It is the answer to a question (a plan check): sent to the session. |
//! | [`Mode::Work`] | A stop word ("stop", "wait, stop", "stop the task") sets the cancel flag. Speech that starts within the merge window after the request is a continuation of it ("… and turn on dark mode"): the run is cancelled and the session runs the joined request. Anything else is ignored. |
//!
//! In every mode a recording that holds only Parachute's own voice is dropped.
//! The mode is read when an utterance ends, so a request begun while the answer
//! is still being spoken is a request.

use crate::hear::{Ended, HearOptions, Heard, hear};
use crate::stt::Stt;
use crate::utterance::stops_work;
use anyhow::Result;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// What the session is doing, as far as hearing goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Mode {
    Request = 0,
    Reply = 1,
    Work = 2,
}

/// What the user said while Parachute worked, when it matters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkVerdict {
    /// A stop word.
    Stopped,
    /// More of the request, said after the turn had been closed.
    Continuation(String),
}

#[derive(Default)]
struct Shared {
    mode: AtomicU8,
    quit: AtomicBool,
    verdict: Mutex<Option<WorkVerdict>>,
    /// Speech starting before this instant continues the request being worked on.
    merge_until: Mutex<Option<Instant>>,
    ignored: Mutex<Vec<String>>,
}

/// The listening thread of a session.
pub struct Ear {
    heard: Receiver<Result<Heard>>,
    shared: Arc<Shared>,
    cancel: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl Ear {
    /// Start listening to `source`. `interrupt` ends the recording in progress
    /// (the talk key); `cancel` is set when the user says a stop word, or goes on
    /// with the request, while Parachute works.
    pub fn spawn(
        source: Receiver<Vec<i16>>,
        stt: Arc<dyn Stt>,
        opts: HearOptions,
        interrupt: Arc<AtomicBool>,
        cancel: Arc<AtomicBool>,
    ) -> Self {
        let (tx, heard) = channel();
        let shared = Arc::new(Shared::default());
        let (sh, cancel2) = (shared.clone(), cancel.clone());
        let handle = std::thread::spawn(move || {
            while !sh.quit.load(Ordering::SeqCst) {
                let result = hear(&source, &interrupt, stt.clone(), &opts);
                if sh.quit.load(Ordering::SeqCst) {
                    break;
                }
                let h = match result {
                    Ok(h) => h,
                    Err(e) => {
                        // A failed transcription: the session decides what to say.
                        if sh.mode.load(Ordering::SeqCst) == Mode::Work as u8 || tx.send(Err(e)).is_err() {
                            continue;
                        }
                        continue;
                    }
                };
                if h.ended == Ended::Stopped {
                    interrupt.store(false, Ordering::SeqCst);
                }
                let closed = h.ended == Ended::SourceClosed;
                if sh.mode.load(Ordering::SeqCst) == Mode::Work as u8 {
                    sh.at_work(&h, &cancel2);
                } else if (!h.echo_only || closed) && tx.send(Ok(h)).is_err() {
                    break;
                }
                if closed {
                    break;
                }
            }
        });
        Self {
            heard,
            shared,
            cancel,
            handle: Some(handle),
        }
    }

    /// Route what is heard from now on as a request or a reply.
    pub fn set_mode(&self, mode: Mode) {
        self.shared.mode.store(mode as u8, Ordering::SeqCst);
    }

    /// Parachute starts working. Speech that starts before `merge_until` continues
    /// the request; `None` turns merging off.
    pub fn work(&self, merge_until: Option<Instant>) {
        if let Ok(mut m) = self.shared.merge_until.lock() {
            *m = merge_until;
        }
        if let Ok(mut v) = self.shared.verdict.lock() {
            *v = None;
        }
        self.set_mode(Mode::Work);
    }

    /// What the user said during the work, if it stopped or continued it.
    pub fn take_verdict(&self) -> Option<WorkVerdict> {
        self.shared.verdict.lock().ok().and_then(|mut v| v.take())
    }

    /// A handle another thread can ask about the work in progress.
    pub fn watch(&self) -> WorkWatch {
        WorkWatch(self.shared.clone())
    }

    /// What was heard during work and ignored, for the log.
    pub fn take_ignored(&self) -> Vec<String> {
        self.shared
            .ignored
            .lock()
            .map(|mut i| std::mem::take(&mut *i))
            .unwrap_or_default()
    }

    /// The flag set when the user stops or continues the work by voice.
    pub fn cancel_flag(&self) -> Arc<AtomicBool> {
        self.cancel.clone()
    }

    /// The next request or reply. Returns `None` when `give_up` turns true (it is
    /// asked every 30 ms), or when the source has closed and nothing is left.
    pub fn next(&self, give_up: &dyn Fn() -> bool) -> Option<Result<Heard>> {
        loop {
            match self.heard.recv_timeout(Duration::from_millis(30)) {
                Ok(h) => return Some(h),
                Err(RecvTimeoutError::Disconnected) => return None,
                Err(RecvTimeoutError::Timeout) if give_up() => return None,
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

/// What the user did during the work so far, readable from any thread.
#[derive(Clone)]
pub struct WorkWatch(Arc<Shared>);

impl WorkWatch {
    /// True when the user went on with the request: the run is cancelled to be
    /// started again with all of it, not stopped.
    pub fn continued(&self) -> bool {
        self.0
            .verdict
            .lock()
            .is_ok_and(|v| matches!(*v, Some(WorkVerdict::Continuation(_))))
    }
}

impl Shared {
    fn at_work(&self, h: &Heard, cancel: &AtomicBool) {
        if h.text.is_empty() {
            return;
        }
        let merge = self.merge_until.lock().ok().and_then(|m| *m);
        let may_go_on = h.speech_start.zip(merge).is_some_and(|(s, until)| s <= until);
        let verdict = if stops_work(&h.text, may_go_on) {
            Some(WorkVerdict::Stopped)
        } else if may_go_on {
            Some(WorkVerdict::Continuation(h.text.clone()))
        } else {
            None
        };
        match verdict {
            Some(v) => {
                // The verdict first: whoever sees the flag must find the reason.
                if let Ok(mut slot) = self.verdict.lock() {
                    // A stop outranks a continuation heard before it.
                    if *slot != Some(WorkVerdict::Stopped) {
                        *slot = Some(v);
                    }
                }
                cancel.store(true, Ordering::SeqCst);
            }
            None => {
                if let Ok(mut i) = self.ignored.lock() {
                    i.push(h.text.clone());
                }
            }
        }
    }
}

impl Drop for Ear {
    fn drop(&mut self) {
        self.shared.quit.store(true, Ordering::SeqCst);
        // The thread ends at its next utterance or when the source closes; do not
        // wait for a microphone that may stay silent.
        drop(self.handle.take());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hear::pace;
    use crate::speaker::{NullOut, Speaker};
    use crate::tts::{Sink, Tts};
    use crate::turn::TurnConfig;

    /// A voice at `amp`: loud and soft syllables.
    fn voice(ms: u32, amp: f32) -> Vec<i16> {
        let mut out = Vec::new();
        let mut loud = true;
        for _ in 0..ms / 120 {
            let a = if loud { amp } else { amp * 0.3 };
            out.extend((0..16 * 120).map(|i| ((i as f32 * 0.07).sin() * a * 32767.0) as i16));
            loud = !loud;
        }
        out
    }

    fn quiet(ms: u32) -> Vec<i16> {
        vec![0; 16 * ms as usize]
    }

    /// "Recognises" a recording by its loudest sample: each test voice has its own level.
    struct ByLevel;

    impl Stt for ByLevel {
        fn name(&self) -> &str {
            "by-level"
        }
        fn stays_local(&self) -> bool {
            true
        }
        fn transcribe(&self, pcm: &[i16], _rate: u32) -> Result<String> {
            let peak = pcm.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0) as f32 / 32767.0;
            Ok(match peak {
                p if p > 0.75 => "Stop.",
                p if p > 0.55 => "and turn on dark mode.",
                p if p > 0.35 => "Open the files app.",
                p if p > 0.15 => "Done. The folder is open.",
                _ => "",
            }
            .to_string())
        }
    }

    const STOP: f32 = 0.9;
    const MORE: f32 = 0.65;
    const REQUEST: f32 = 0.45;
    const ECHO: f32 = 0.25;

    fn opts() -> HearOptions {
        HearOptions {
            turn: TurnConfig::fixed(300),
            no_speech_s: None,
            ..HearOptions::default()
        }
    }

    fn ear(audio: Vec<i16>, opts: HearOptions) -> (Ear, Arc<AtomicBool>) {
        let cancel = Arc::new(AtomicBool::new(false));
        let e = Ear::spawn(
            pace(audio, true),
            Arc::new(ByLevel),
            opts,
            Arc::new(AtomicBool::new(false)),
            cancel.clone(),
        );
        (e, cancel)
    }

    fn text(e: &Ear) -> Option<String> {
        e.next(&|| false).map(|h| h.unwrap().text)
    }

    #[test]
    fn requests_follow_each_other_without_reopening() {
        let mut audio = quiet(200);
        audio.extend(voice(600, REQUEST));
        audio.extend(quiet(700));
        audio.extend(voice(600, REQUEST));
        audio.extend(quiet(700));
        let (e, _) = ear(audio, opts());
        assert_eq!(text(&e).as_deref(), Some("Open the files app."));
        assert_eq!(text(&e).as_deref(), Some("Open the files app."));
        // The source closed: one empty last recording, then nothing.
        assert_eq!(text(&e).as_deref(), Some(""));
        assert_eq!(text(&e), None);
    }

    #[test]
    fn a_stop_word_during_work_cancels_and_other_speech_is_ignored() {
        let mut audio = quiet(200);
        audio.extend(voice(600, REQUEST)); // not a stop word, outside any merge window
        audio.extend(quiet(600));
        audio.extend(voice(480, STOP));
        audio.extend(quiet(600));
        let (e, cancel) = ear(audio, opts());
        e.work(None);
        let t0 = Instant::now();
        while !cancel.load(Ordering::SeqCst) && t0.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(e.take_verdict(), Some(WorkVerdict::Stopped));
        assert_eq!(e.take_ignored(), ["Open the files app."]);
        // The stop took the stop word's length plus the silence, not more.
        let ms = t0.elapsed().as_millis();
        assert!((1900..2700).contains(&ms), "{ms}");
    }

    #[test]
    fn speech_soon_after_the_request_continues_it() {
        let mut audio = quiet(300);
        audio.extend(voice(600, MORE));
        audio.extend(quiet(600));
        let (e, cancel) = ear(audio, opts());
        e.work(Some(Instant::now() + Duration::from_secs(2)));
        let t0 = Instant::now();
        while !cancel.load(Ordering::SeqCst) && t0.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            e.take_verdict(),
            Some(WorkVerdict::Continuation("and turn on dark mode.".into()))
        );
    }

    /// Speaks for about two seconds, in real time.
    struct Answer;

    impl Tts for Answer {
        fn name(&self) -> &str {
            "answer"
        }
        fn id(&self) -> String {
            "answer".into()
        }
        fn speak(&self, _text: &str, out: Sink) -> Result<()> {
            for _ in 0..100 {
                std::thread::sleep(Duration::from_millis(20));
                if !out(16000, &[1; 320]) {
                    break;
                }
            }
            Ok(())
        }
    }

    #[test]
    fn our_own_voice_is_not_a_request_and_talking_over_it_cuts_it() {
        let sp = Speaker::spawn(Box::new(|first| Ok(Box::new(NullOut(first)))));
        // The microphone hears the answer (an echo), and half way through the user
        // talks over it, louder, and goes on after it.
        let mut audio = quiet(100);
        audio.extend(voice(480, ECHO));
        audio.extend(voice(960, REQUEST));
        audio.extend(quiet(800));
        // A second answer nobody talks over.
        audio.extend(voice(840, ECHO));
        audio.extend(quiet(800));
        let o = HearOptions {
            voice: Some(sp.voice()),
            ..opts()
        };
        sp.say(Arc::new(Answer), "Done. The folder is open.");
        let (e, _) = ear(audio, o);
        let t0 = Instant::now();
        let h = e.next(&|| false).unwrap().unwrap();
        assert_eq!(h.text, "Open the files app.");
        assert!(h.barged, "the answer was cut");
        sp.wait();
        // The answer was cut when the user was heard, well before its two seconds
        // and the request's own end.
        let spoke = sp.voice().said_since(t0, Duration::from_secs(9));
        assert_eq!(spoke, "Done. The folder is open.");
        assert!(!sp.voice().speaking());
        // The second answer: only echo, so no request comes out of it.
        sp.say(Arc::new(Answer), "Done. The folder is open.");
        assert_eq!(
            text(&e).as_deref(),
            Some(""),
            "only the closing recording is left"
        );
    }
}
