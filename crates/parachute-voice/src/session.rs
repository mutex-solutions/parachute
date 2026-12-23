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
//! | [`Mode::Work`] | A stop ("stop", "wait, stop", "Stop! Don't do that!", "No, don't!") sets the cancel flag. Speech that starts within the merge window after the request is a continuation of it ("… and turn on dark mode"): the run is cancelled and the session runs the joined request. Anything else is ignored. |
//!
//! In every mode a recording that holds only Parachute's own voice is dropped.
//! The mode is read when an utterance ends, not when its transcript arrives, so what
//! was said during the work never becomes the next request, and a request begun while
//! the answer is still being spoken is a request. A reply must also begin after its
//! question was asked.

use crate::hear::{Ended, HearOptions, Heard, Steer, record};
use crate::stt::Stt;
use crate::utterance::halts_work;
use anyhow::{Result, anyhow};
use std::cell::Cell;
use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// What the session is doing, as far as hearing goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum Mode {
    #[default]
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

/// The mode, and which question or which work it is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Moment {
    mode: Mode,
    question: u64,
    work: u64,
}

#[derive(Default)]
struct Shared {
    now: Mutex<Moment>,
    quit: AtomicBool,
    /// With `once`: the request was recorded, no other is wanted.
    got_one: AtomicBool,
    verdict: Mutex<Option<WorkVerdict>>,
    /// Speech starting before this instant continues the request being worked on.
    merge_until: Mutex<Option<Instant>>,
    ignored: Mutex<Vec<String>>,
    /// Someone is speaking: a recording has begun and is not in the line yet.
    speaking: AtomicBool,
    /// Why the last recording made during work could not be transcribed.
    failed: Mutex<Option<String>>,
    /// How often that happened: who takes [`Self::failed`] must not hide it from another reader.
    failures: AtomicUsize,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A recording that waits for its transcript, and for those made before it.
struct Slot {
    ticket: u64,
    /// The mode when speech began and when the recording ended.
    began: Moment,
    ended: Moment,
    /// The talk key was pressed after the recording had ended by itself.
    key: bool,
    result: Option<Result<Heard>>,
}

/// Hands out what was heard in the order it was said.
struct Desk {
    shared: Arc<Shared>,
    cancel: Arc<AtomicBool>,
    line: Arc<Mutex<VecDeque<Slot>>>,
    tx: Sender<Result<Heard>>,
}

/// The listening thread of a session.
pub struct Ear {
    heard: Receiver<Result<Heard>>,
    shared: Arc<Shared>,
    cancel: Arc<AtomicBool>,
    /// The desk's line. Not the desk: it holds the sender, and [`Ear::next`] must see it go.
    line: Arc<Mutex<VecDeque<Slot>>>,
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
        let line = Arc::<Mutex<VecDeque<Slot>>>::default();
        let desk = Arc::new(Desk {
            shared: shared.clone(),
            cancel: cancel.clone(),
            line: line.clone(),
            tx,
        });
        let handle = std::thread::spawn(move || listen(&source, &stt, &opts, &interrupt, &desk));
        Self {
            heard,
            shared,
            cancel,
            line,
            handle: Some(handle),
        }
    }

    /// Route what is heard from now on as a request or a reply. Each switch to
    /// [`Mode::Reply`] is a new question: only an answer begun after it counts.
    pub fn set_mode(&self, mode: Mode) {
        let mut now = lock(&self.shared.now);
        now.mode = mode;
        if mode == Mode::Reply {
            now.question += 1;
        }
        self.shared.got_one.store(false, Ordering::SeqCst);
    }

    /// Parachute starts working. Speech that starts before `merge_until` continues
    /// the request; `None` turns merging off.
    pub fn work(&self, merge_until: Option<Instant>) {
        *lock(&self.shared.merge_until) = merge_until;
        *lock(&self.shared.verdict) = None;
        {
            let mut now = lock(&self.shared.now);
            // Starting again with more of the request is the same work.
            if now.mode == Mode::Request {
                now.work += 1;
            }
            now.mode = Mode::Work;
        }
        // Said after the request while its transcript was being made.
        self.catch_up();
    }

    /// What was heard, and nobody has asked for yet, belongs to the work: a stop in it counts,
    /// the rest is dropped. So nothing old can answer a question, and no stop is lost behind an
    /// answer.
    pub fn catch_up(&self) {
        while let Ok(h) = self.heard.try_recv() {
            if let Ok(h) = h {
                self.shared.at_work(&h, &self.cancel);
            }
        }
    }

    /// Waits until the words being said now are understood, at most `max`, or until `give_up`.
    /// A stop among them has then set the cancel flag. What else was said, and nobody has asked
    /// for yet, is in the result.
    ///
    /// For the moment between a click that allows a risky step and the step itself: "Stop!" may
    /// have begun before the click. Call it before the mode changes: with `once` nothing is heard
    /// in [`Mode::Work`].
    pub fn hear_out(&self, max: Duration, give_up: &dyn Fn() -> bool) -> HeardOut {
        let before = lock(&self.shared.ignored).len();
        let failures = self.shared.failures.load(Ordering::SeqCst);
        let since = Instant::now();
        // The line is held while an entry is passed on: empty means that all of it was.
        while (self.shared.speaking.load(Ordering::SeqCst) || !lock(&self.line).is_empty())
            && since.elapsed() < max
            && !give_up()
        {
            std::thread::sleep(Duration::from_millis(10));
        }
        while let Ok(h) = self.heard.try_recv() {
            match h {
                Ok(h) => self.shared.at_work(&h, &self.cancel),
                Err(e) => self.shared.fail(&e),
            }
        }
        HeardOut {
            said: lock(&self.shared.ignored).iter().skip(before).cloned().collect(),
            failed: self.shared.failures.load(Ordering::SeqCst) != failures,
        }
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

    /// Why something said during the work could not be transcribed, once. It may
    /// have been a stop word.
    pub fn take_failure(&self) -> Option<String> {
        lock(&self.shared.failed).take()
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

/// What [`Ear::hear_out`] heard beside a stop.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct HeardOut {
    pub said: Vec<String>,
    /// Something was said that could not be transcribed. It may have been a stop.
    pub failed: bool,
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

    /// See [`Ear::take_failure`].
    pub fn take_failure(&self) -> Option<String> {
        lock(&self.0.failed).take()
    }
}

/// Record one utterance after the other until the source closes. Speech-to-text runs
/// on threads of its own, so that a slow one does not keep a "stop" from being heard.
fn listen(
    source: &Receiver<Vec<i16>>,
    stt: &Arc<dyn Stt>,
    opts: &HearOptions,
    interrupt: &AtomicBool,
    desk: &Arc<Desk>,
) {
    let sh = &desk.shared;
    let deaf = || {
        opts.once
            && match lock(&sh.now).mode {
                Mode::Request => sh.got_one.load(Ordering::SeqCst),
                Mode::Reply => false,
                Mode::Work => true,
            }
    };
    let mut noise_db = None;
    let mut ticket = 0;
    while !sh.quit.load(Ordering::SeqCst) {
        if deaf() {
            if let Err(RecvTimeoutError::Disconnected) = source.recv_timeout(Duration::from_millis(20)) {
                break;
            }
            continue;
        }
        let began = Cell::new(*lock(&sh.now));
        let steer = Steer {
            quit: &|| sh.quit.load(Ordering::SeqCst) || deaf(),
            request: &|| lock(&sh.now).mode == Mode::Request,
            started: &|on| {
                began.set(*lock(&sh.now));
                sh.speaking.store(on, Ordering::SeqCst);
            },
        };
        let Some(rec) = record(source, interrupt, stt.clone(), opts, &steer, &mut noise_db) else {
            sh.speaking.store(false, Ordering::SeqCst);
            continue;
        };
        let ended = *lock(&sh.now);
        let closed = rec.ended == Ended::SourceClosed;
        if rec.ended == Ended::Stopped {
            interrupt.store(false, Ordering::SeqCst);
            // The recording had already ended by itself: the key was meant for it.
            if !rec.started
                && let Some(slot) = lock(&desk.line).back_mut()
            {
                slot.key = true;
                continue;
            }
        }
        if ended.mode == Mode::Request {
            sh.got_one.store(true, Ordering::SeqCst);
        }
        ticket += 1;
        lock(&desk.line).push_back(Slot {
            ticket,
            began: began.get(),
            ended,
            key: false,
            result: None,
        });
        sh.speaking.store(false, Ordering::SeqCst); // In the line now: never in neither.
        let transcribe = {
            let (stt, opts, desk) = (stt.clone(), opts.clone(), desk.clone());
            let started = rec.started;
            let run = move || {
                if desk.shared.quit.load(Ordering::SeqCst) {
                    return;
                }
                let result = catch_unwind(AssertUnwindSafe(|| rec.transcribe(stt.as_ref(), &opts)))
                    .unwrap_or_else(|_| Err(anyhow!("the speech-to-text backend crashed")));
                desk.finish(ticket, result);
            };
            (started, run)
        };
        match transcribe {
            (true, run) => drop(std::thread::spawn(run)),
            (false, run) => run(),
        }
        if closed {
            break;
        }
    }
}

impl Desk {
    /// The transcript of `ticket` is there: pass on everything whose turn it is.
    fn finish(&self, ticket: u64, result: Result<Heard>) {
        let mut line = lock(&self.line);
        let Some(at) = line.iter().position(|s| s.ticket == ticket) else {
            return;
        };
        // A stop does not wait for what was said before it.
        if let Ok(h) = &result
            && self.shared.during_work(&line[at])
            && self.shared.meaning(h).0
        {
            self.shared.at_work(h, &self.cancel);
            line.remove(at);
        } else {
            line[at].result = Some(result);
        }
        while line.front().is_some_and(|s| s.result.is_some()) {
            if let Some(slot) = line.pop_front() {
                self.route(slot);
            }
        }
    }

    fn route(&self, slot: Slot) {
        let sh = &self.shared;
        let now = *lock(&sh.now);
        let work = sh.during_work(&slot);
        let Some(result) = slot.result else { return };
        let mut h = match result {
            Ok(h) => h,
            Err(e) if work => {
                sh.fail(&e);
                return;
            }
            // A failed transcription: the session decides what to say.
            Err(e) => {
                let _ = self.tx.send(Err(e));
                return;
            }
        };
        if slot.key && h.text.is_empty() {
            h.ended = Ended::Stopped;
        }
        if work {
            sh.at_work(&h, &self.cancel);
        } else if slot.ended.mode != now.mode || slot.ended.question != now.question {
            // The question it answered, or the work it was said in, is over.
            sh.ignore(&h);
        } else if !h.echo_only || matches!(h.ended, Ended::SourceClosed | Ended::Stopped) {
            let _ = self.tx.send(Ok(h));
        } else {
            sh.got_one.store(false, Ordering::SeqCst);
        }
    }
}

impl Shared {
    /// Something said could not be transcribed.
    fn fail(&self, e: &anyhow::Error) {
        *lock(&self.failed) = Some(format!("{e:#}"));
        self.failures.fetch_add(1, Ordering::SeqCst);
    }

    /// Whether a recording counts as said during the work going on now.
    fn during_work(&self, slot: &Slot) -> bool {
        let now = *lock(&self.now);
        if now.mode == Mode::Request {
            return false;
        }
        match slot.ended.mode {
            Mode::Work => slot.ended.work == now.work,
            // Begun before the question was asked: not an answer to it.
            Mode::Reply => {
                slot.ended.work == now.work
                    && (slot.began.question != now.question || now.mode != Mode::Reply)
            }
            Mode::Request => true,
        }
    }

    fn ignore(&self, h: &Heard) {
        if !h.text.is_empty() {
            lock(&self.ignored).push(h.text.clone());
        }
    }

    /// What was said during work: (asks to stop, goes on with the request).
    fn meaning(&self, h: &Heard) -> (bool, bool) {
        let merge = *lock(&self.merge_until);
        let may_go_on = h.speech_start.zip(merge).is_some_and(|(s, until)| s <= until);
        (
            halts_work(&h.text, may_go_on),
            // Said wholly under "On it.": more likely those words, misheard.
            may_go_on && !h.over_own_voice,
        )
    }

    fn at_work(&self, h: &Heard, cancel: &AtomicBool) {
        if h.text.is_empty() {
            return;
        }
        let (stop, continues) = self.meaning(h);
        if !stop && !continues {
            self.ignore(h);
            return;
        }
        // The verdict first: whoever sees the flag must find the reason.
        let mut slot = lock(&self.verdict);
        *slot = Some(match slot.take() {
            // A stop outranks a continuation heard before or after it.
            _ if stop => WorkVerdict::Stopped,
            Some(WorkVerdict::Stopped) => WorkVerdict::Stopped,
            Some(WorkVerdict::Continuation(before)) => {
                let before = before.trim_end_matches(['.', ',', '!', '?', ' ']);
                WorkVerdict::Continuation(format!("{before} {}", h.text))
            }
            // Cancelled already, and not by a continuation: the user pressed stop.
            None if cancel.load(Ordering::SeqCst) => WorkVerdict::Stopped,
            None => WorkVerdict::Continuation(h.text.clone()),
        });
        cancel.store(true, Ordering::SeqCst);
    }
}

impl Drop for Ear {
    fn drop(&mut self) {
        // The recording in progress is dropped, not transcribed.
        self.shared.quit.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::Clock;
    use crate::hear::{Paced, pace_on};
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
            clock: Clock::manual(),
            ..HearOptions::default()
        }
    }

    fn ear(audio: Vec<i16>, opts: HearOptions) -> (Ear, Arc<AtomicBool>) {
        let cancel = Arc::new(AtomicBool::new(false));
        let e = Ear::spawn(
            pace_on(&opts.clock, audio),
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
        let o = opts();
        let clock = o.clock.clone();
        let (source, rx) = Paced::new(&clock);
        let cancel = Arc::new(AtomicBool::new(false));
        let e = Ear::spawn(rx, Arc::new(ByLevel), o, Arc::default(), cancel.clone());
        e.work(None);
        // The stop word ends at 1880 ms.
        let (before, after) = audio.split_at(16 * 1880);
        assert!(source.play(before));
        assert!(!cancel.load(Ordering::SeqCst), "nobody said stop yet");
        // The stop takes the 300 ms of silence and a detector window or two, not more:
        // the microphone stays open and silent, and no more time passes.
        assert!(source.play(&after[..16 * 380]));
        let t0 = Instant::now();
        while !cancel.load(Ordering::SeqCst) && t0.elapsed() < Duration::from_secs(60) {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(cancel.load(Ordering::SeqCst));
        drop(source);
        assert!(e.next(&|| false).is_none());
        assert_eq!(e.take_verdict(), Some(WorkVerdict::Stopped));
        assert_eq!(e.take_ignored(), ["Open the files app."]);
    }

    #[test]
    fn speech_soon_after_the_request_continues_it() {
        let mut audio = quiet(300);
        audio.extend(voice(600, MORE));
        audio.extend(quiet(600));
        let o = opts();
        let until = o.clock.now() + Duration::from_secs(2);
        let (source, rx) = Paced::new(&o.clock);
        let cancel = Arc::new(AtomicBool::new(false));
        let e = Ear::spawn(rx, Arc::new(ByLevel), o, Arc::default(), cancel.clone());
        e.work(Some(until));
        assert!(source.play(&audio));
        drop(source);
        assert!(e.next(&|| false).is_none());
        assert!(cancel.load(Ordering::SeqCst));
        assert_eq!(
            e.take_verdict(),
            Some(WorkVerdict::Continuation("and turn on dark mode.".into()))
        );
    }

    /// Speaks for two seconds, unless it is cut.
    struct Answer(Clock);

    impl Tts for Answer {
        fn name(&self) -> &str {
            "answer"
        }
        fn id(&self) -> String {
            "answer".into()
        }
        fn speak(&self, _text: &str, out: Sink) -> Result<()> {
            let end = self.0.now() + Duration::from_secs(2);
            while out(16000, &[1; 320]) && self.0.now() < end {
                std::thread::sleep(Duration::from_millis(1));
            }
            Ok(())
        }
    }

    #[test]
    fn our_own_voice_is_not_a_request_and_talking_over_it_cuts_it() {
        let o = opts();
        let clock = o.clock.clone();
        let sp = Speaker::spawn_on(clock.clone(), Box::new(|first| Ok(Box::new(NullOut(first)))));
        let answer = || {
            sp.say(Arc::new(Answer(clock.clone())), "Done. The folder is open.");
            while sp.voice().playing_since().is_none() {
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        let (source, rx) = Paced::new(&clock);
        let o = HearOptions {
            voice: Some(sp.voice()),
            ..o
        };
        let e = Ear::spawn(rx, Arc::new(ByLevel), o, Arc::default(), Arc::default());
        let t0 = clock.now();
        answer();
        // The microphone hears the answer (an echo), and half way through the user
        // talks over it, louder, and goes on after it.
        let said = [quiet(100), voice(480, ECHO), voice(960, REQUEST), quiet(400)].concat();
        assert!(source.play(&said));
        let h = e.next(&|| false).unwrap().unwrap();
        assert_eq!(h.text, "Open the files app.");
        assert!(h.barged, "the answer was cut");
        // Its two seconds are not over (no sound, no time): only the cut ends it.
        assert!(clock.now() < t0 + Duration::from_secs(2));
        sp.wait();
        let spoke = sp.voice().said_since(t0, Duration::from_secs(9));
        assert_eq!(spoke, "Done. The folder is open.");
        assert!(!sp.voice().speaking());
        // A second answer nobody talks over: only echo, so no request comes out of it.
        answer();
        assert!(source.play(&[voice(840, ECHO), quiet(1600)].concat()));
        drop(source);
        assert_eq!(
            text(&e).as_deref(),
            Some(""),
            "only the closing recording is left"
        );
    }

    #[test]
    fn a_stop_being_said_is_waited_for() {
        let o = opts();
        let (source, rx) = Paced::new(&o.clock);
        let cancel = Arc::new(AtomicBool::new(false));
        let e = Ear::spawn(rx, Arc::new(ByLevel), o, Arc::default(), cancel.clone());
        e.work(None);
        e.set_mode(Mode::Reply);
        let quick = || e.hear_out(Duration::from_secs(60), &|| false);
        assert_eq!(quick(), HeardOut::default(), "nobody speaks: no wait");
        // The word has begun when a click answers the question.
        assert!(source.play(&[quiet(300), voice(480, STOP)].concat()));
        let t0 = Instant::now();
        while !e.shared.speaking.load(Ordering::SeqCst) && t0.elapsed() < Duration::from_secs(60) {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(!cancel.load(Ordering::SeqCst), "it is not over yet");
        std::thread::scope(|s| {
            s.spawn(|| assert!(source.play(&quiet(600))));
            quick();
        });
        assert!(cancel.load(Ordering::SeqCst));
        assert_eq!(e.take_verdict(), Some(WorkVerdict::Stopped));
        // It never waits longer than told.
        assert!(source.play(&[quiet(300), voice(480, REQUEST)].concat()));
        while !e.shared.speaking.load(Ordering::SeqCst) && t0.elapsed() < Duration::from_secs(60) {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(
            e.hear_out(Duration::from_millis(50), &|| false),
            HeardOut::default()
        );
    }
}
