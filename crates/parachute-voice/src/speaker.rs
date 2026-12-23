//! Speaking in the background: phrases are queued, synthesized and played on a
//! thread of their own, so the agent keeps working while the acknowledgement plays.

use crate::clock::Clock;
use crate::tts::Tts;
use anyhow::{Result, anyhow};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How long a spoken phrase stays in the log.
const KEEP: Duration = Duration::from_secs(60);
/// A speech server that sends nothing for this long is given up on.
const SERVER_SILENT: Duration = Duration::from_secs(20);

/// After a cut, a backend gets this long to end before the next phrase.
const BACKEND_STOPS: Duration = Duration::from_millis(250);

/// The wall time of the first audible sample, shared between the speaker and its output.
pub type FirstSound = Arc<Mutex<Option<Instant>>>;

/// Where speech goes: a sound card, or nowhere.
pub trait AudioOut {
    /// Queue mono samples at `rate` for playback.
    fn play(&mut self, rate: u32, samples: &[i16]) -> Result<()>;
    /// Block until everything queued has been heard.
    fn drain(&mut self);
    /// Drop what is queued and not yet heard (the user talked over it).
    fn clear(&mut self) {}
    /// Like [`drain`](Self::drain), but return early once `go_on` is false.
    fn drain_while(&mut self, go_on: &dyn Fn() -> bool) {
        if go_on() {
            self.drain();
        }
    }
}

/// An output that plays nothing. It marks the first sound when samples arrive.
pub struct NullOut(pub FirstSound);

impl AudioOut for NullOut {
    fn play(&mut self, _rate: u32, samples: &[i16]) -> Result<()> {
        if !samples.is_empty()
            && let Ok(mut f) = self.0.lock()
        {
            f.get_or_insert_with(Instant::now);
        }
        Ok(())
    }

    fn drain(&mut self) {}
}

/// Opens the output on the speaker's thread (sound card streams are not `Send`).
pub type Opener = Box<dyn FnOnce(FirstSound) -> Result<Box<dyn AudioOut>> + Send>;

enum Cmd {
    /// Text, voice, and the cut generation it was queued in.
    Say(String, Arc<dyn Tts>, u64),
    Wait(Sender<()>),
}

/// What the synthesis of one phrase hands to the speaker thread.
enum Part {
    Samples(u32, Vec<i16>),
    End(Result<()>),
}

/// Synthesize `text` on a thread of its own, so that a cut does not have to wait for
/// a speech server that stalls. The thread ends once `wanted` is false or the
/// receiver is gone, at the latest when its request times out.
fn synthesize(tts: Arc<dyn Tts>, text: String, wanted: Arc<AtomicBool>) -> Receiver<Part> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let end = tts.speak(&text, &mut |rate, s| {
            wanted.load(Ordering::SeqCst) && tx.send(Part::Samples(rate, s.to_vec())).is_ok()
        });
        let _ = tx.send(Part::End(end));
    });
    rx
}

/// What the speaker is doing, shared with listeners so they can tell an echo of
/// Parachute's own voice from the user (see [`crate::echo`]).
#[derive(Default)]
struct State {
    /// Phrases queued or playing.
    busy: AtomicU64,
    /// Bumped by [`Speaker::cut`]; phrases of an older generation are dropped.
    generation: AtomicU64,
    /// When each phrase started and (once it has) ended, with its text.
    log: Mutex<Vec<Spoken>>,
}

/// One phrase Parachute spoke.
#[derive(Debug, Clone)]
pub struct Spoken {
    pub text: String,
    pub start: Instant,
    pub end: Option<Instant>,
}

/// A cheap handle to a [`Speaker`]'s state, for the listening side.
#[derive(Clone)]
pub struct Voice(Arc<State>);

impl Voice {
    /// True while a phrase is queued or playing.
    pub fn speaking(&self) -> bool {
        self.0.busy.load(Ordering::SeqCst) > 0
    }

    /// Everything spoken (or being spoken) since `since`, joined. A phrase counts
    /// until `tail` after it ended: the room and the device still carry it.
    pub fn said_since(&self, since: Instant, tail: Duration) -> String {
        let Ok(log) = self.0.log.lock() else {
            return String::new();
        };
        log.iter()
            .filter(|s| s.end.is_none_or(|e| e + tail >= since))
            .map(|s| s.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// The phrases heard at some moment between `since` and `until` (with `tail`).
    pub fn spoken_between(&self, since: Instant, until: Instant, tail: Duration) -> Vec<Spoken> {
        let Ok(log) = self.0.log.lock() else {
            return Vec::new();
        };
        log.iter()
            .filter(|s| s.start <= until && s.end.is_none_or(|e| e + tail >= since))
            .cloned()
            .collect()
    }

    /// True when a phrase was playing at some moment since `since` (with `tail`).
    pub fn spoke_since(&self, since: Instant, tail: Duration) -> bool {
        !self.said_since(since, tail).is_empty()
    }

    /// When the phrase now playing started, if one is.
    pub fn playing_since(&self) -> Option<Instant> {
        let log = self.0.log.lock().ok()?;
        log.iter().rev().find(|s| s.end.is_none()).map(|s| s.start)
    }

    /// Stop speaking now: the phrase being spoken is cut and queued ones are dropped.
    pub fn cut(&self) {
        self.0.generation.fetch_add(1, Ordering::SeqCst);
    }

    /// Counts the cuts so far. Speech queued later belongs to the next generation.
    pub fn generation(&self) -> u64 {
        self.0.generation.load(Ordering::SeqCst)
    }

    /// [`cut`](Self::cut), unless that speech was cut already and other speech may
    /// have taken its place.
    pub fn cut_if(&self, generation: u64) -> bool {
        self.0
            .generation
            .compare_exchange(generation, generation + 1, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }

    /// A voice that never speaks, for runs without text-to-speech and for tests.
    pub fn silent() -> Self {
        Self(Arc::new(State::default()))
    }

    /// Record a phrase as spoken from `start` to `end` (for outputs that play
    /// outside a [`Speaker`]).
    pub fn note(&self, text: &str, start: Instant, end: Option<Instant>) {
        if let Ok(mut log) = self.0.log.lock() {
            log.push(Spoken {
                text: text.to_string(),
                start,
                end,
            });
        }
    }
}

/// A queue of phrases, spoken in order.
pub struct Speaker {
    tx: Option<Sender<Cmd>>,
    first: FirstSound,
    handle: Option<JoinHandle<()>>,
    state: Arc<State>,
}

impl Speaker {
    /// Start the speaker thread. `open` runs once, on that thread, when the first
    /// phrase arrives; if it fails, nothing is spoken (nor taken for spoken).
    pub fn spawn(open: Opener) -> Self {
        Self::spawn_on(Clock::default(), open)
    }

    /// [`spawn`](Self::spawn), with the log of what was spoken in the time of `clock`.
    pub fn spawn_on(clock: Clock, open: Opener) -> Self {
        let first: FirstSound = Arc::new(Mutex::new(None));
        let (tx, rx) = channel::<Cmd>();
        let first2 = first.clone();
        let state = Arc::new(State::default());
        let st = state.clone();
        let handle = std::thread::spawn(move || {
            let mut open = Some(open);
            let mut out: Option<Box<dyn AudioOut>> = None;
            let mut muted = false;
            for cmd in rx {
                match cmd {
                    Cmd::Say(text, tts, generation) => {
                        let live = || st.generation.load(Ordering::SeqCst) == generation;
                        if live()
                            && let Some(opener) = open.take()
                        {
                            match opener(first2.clone()) {
                                Ok(o) => out = Some(o),
                                Err(e) => {
                                    eprintln!("parachute: no audio output ({e:#}); speech is muted");
                                    muted = true;
                                }
                            }
                        }
                        let Some(out) = out.as_mut().filter(|_| live() && !muted) else {
                            st.busy.fetch_sub(1, Ordering::SeqCst);
                            continue;
                        };
                        // The phrase enters the log when its first samples arrive, so
                        // "said since" follows the sound, not the synthesis before it.
                        let mut at: Option<Instant> = None;
                        let wanted = Arc::new(AtomicBool::new(true));
                        let parts = synthesize(tts.clone(), text.clone(), wanted.clone());
                        let mut last = Instant::now();
                        let r = loop {
                            let (rate, s) = match parts.recv_timeout(Duration::from_millis(20)) {
                                _ if !live() => break Ok(()),
                                Ok(Part::Samples(rate, s)) => (rate, s),
                                Ok(Part::End(end)) => break end,
                                Err(RecvTimeoutError::Timeout) if last.elapsed() < SERVER_SILENT => {
                                    continue;
                                }
                                Err(RecvTimeoutError::Timeout) => {
                                    break Err(anyhow!("the speech server stopped answering"));
                                }
                                Err(RecvTimeoutError::Disconnected) => {
                                    break Err(anyhow!("the speech backend crashed"));
                                }
                            };
                            last = Instant::now();
                            if at.is_none()
                                && let Ok(mut log) = st.log.lock()
                            {
                                let now = clock.now();
                                log.retain(|s| s.end.is_none_or(|e| now.duration_since(e) < KEEP));
                                log.push(Spoken {
                                    text: text.clone(),
                                    start: now,
                                    end: None,
                                });
                                at = Some(now);
                            }
                            if let Err(e) = out.play(rate, &s) {
                                break Err(e);
                            }
                        };
                        wanted.store(false, Ordering::SeqCst);
                        // Wait for the sound itself, so "speaking" covers what is heard,
                        // but give way at once when the user cuts in.
                        if live() {
                            out.drain_while(&live);
                        }
                        if !live() {
                            out.clear();
                        }
                        if at.is_some()
                            && let Ok(mut log) = st.log.lock()
                            && let Some(s) = log.iter_mut().rev().find(|s| Some(s.start) == at)
                        {
                            s.end = Some(clock.now());
                        }
                        st.busy.fetch_sub(1, Ordering::SeqCst);
                        // A backend that plays the sound itself has to stop it before
                        // the process may end.
                        let until = Instant::now() + BACKEND_STOPS;
                        while !live()
                            && let Ok(Part::Samples(..)) =
                                parts.recv_timeout(until.saturating_duration_since(Instant::now()))
                        {
                        }
                        if let Err(e) = r {
                            eprintln!("parachute: could not speak ({}): {e:#}", tts.name());
                        }
                    }
                    Cmd::Wait(done) => {
                        if let Some(o) = out.as_mut() {
                            o.drain();
                        }
                        let _ = done.send(());
                    }
                }
            }
        });
        Self {
            tx: Some(tx),
            first,
            handle: Some(handle),
            state,
        }
    }

    /// Queue `text`, spoken with `tts`.
    pub fn say(&self, tts: Arc<dyn Tts>, text: &str) {
        if let Some(tx) = &self.tx {
            self.state.busy.fetch_add(1, Ordering::SeqCst);
            let generation = self.state.generation.load(Ordering::SeqCst);
            if tx.send(Cmd::Say(text.to_string(), tts, generation)).is_err() {
                self.state.busy.fetch_sub(1, Ordering::SeqCst);
            }
        }
    }

    /// A handle for listeners: is it speaking, what did it say, cut it.
    pub fn voice(&self) -> Voice {
        Voice(self.state.clone())
    }

    /// Stop speaking now and drop what is queued.
    pub fn cut(&self) {
        self.voice().cut();
    }

    /// Block until everything queued so far has been spoken.
    pub fn wait(&self) {
        let (done, rx) = channel();
        if let Some(tx) = &self.tx
            && tx.send(Cmd::Wait(done)).is_ok()
        {
            let _ = rx.recv();
        }
    }

    /// [`wait`](Self::wait), but stop speaking as soon as `go_on` is false.
    pub fn wait_while(&self, go_on: &dyn Fn() -> bool) {
        let (done, rx) = channel();
        let Some(tx) = &self.tx else { return };
        if tx.send(Cmd::Wait(done)).is_err() {
            return;
        }
        let mut cut = false;
        while rx.recv_timeout(Duration::from_millis(20)) == Err(RecvTimeoutError::Timeout) {
            if !cut && !go_on() {
                self.cut();
                cut = true;
            }
        }
    }

    /// When the first sound was played, if any.
    pub fn first_sound(&self) -> Option<Instant> {
        self.first.lock().ok().and_then(|f| *f)
    }

    /// [`first_sound`](Self::first_sound), and re-arm it for the next phrase.
    /// Call after [`wait`](Self::wait) so nothing is playing.
    pub fn take_first_sound(&self) -> Option<Instant> {
        self.first.lock().ok().and_then(|mut f| f.take())
    }
}

impl Drop for Speaker {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tts::Sink;

    struct Beep;

    impl Tts for Beep {
        fn name(&self) -> &str {
            "beep"
        }
        fn id(&self) -> String {
            "beep".into()
        }
        fn speak(&self, text: &str, out: Sink) -> Result<()> {
            if text == "fail" {
                anyhow::bail!("no");
            }
            out(16000, &[1; 160]);
            Ok(())
        }
    }

    struct Recorder(Arc<Mutex<Vec<usize>>>, FirstSound);

    impl AudioOut for Recorder {
        fn play(&mut self, _rate: u32, s: &[i16]) -> Result<()> {
            self.1.lock().unwrap().get_or_insert_with(Instant::now);
            self.0.lock().unwrap().push(s.len());
            Ok(())
        }
        fn drain(&mut self) {}
    }

    #[test]
    fn phrases_play_in_order_and_errors_do_not_stop_the_queue() {
        let played = Arc::new(Mutex::new(Vec::new()));
        let p2 = played.clone();
        let sp = Speaker::spawn(Box::new(move |first| Ok(Box::new(Recorder(p2, first)))));
        let t0 = Instant::now();
        sp.say(Arc::new(Beep), "a");
        sp.say(Arc::new(Beep), "fail");
        sp.say(Arc::new(Beep), "b");
        sp.wait();
        assert_eq!(*played.lock().unwrap(), vec![160, 160]);
        assert!(sp.first_sound().unwrap() >= t0);
    }

    /// A phrase of ten seconds, unless it is cut.
    struct Slow;

    impl Tts for Slow {
        fn name(&self) -> &str {
            "slow"
        }
        fn id(&self) -> String {
            "slow".into()
        }
        fn speak(&self, _text: &str, out: Sink) -> Result<()> {
            for _ in 0..2000 {
                std::thread::sleep(Duration::from_millis(5));
                if !out(16000, &[1; 320]) {
                    break;
                }
            }
            Ok(())
        }
    }

    #[test]
    fn a_cut_stops_the_phrase_and_drops_the_queue() {
        let played = Arc::new(Mutex::new(Vec::new()));
        let p2 = played.clone();
        let sp = Speaker::spawn(Box::new(move |first| Ok(Box::new(Recorder(p2, first)))));
        let voice = sp.voice();
        let t0 = Instant::now();
        sp.say(Arc::new(Slow), "a long answer");
        sp.say(Arc::new(Beep), "never heard");
        while played.lock().unwrap().is_empty() {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(voice.speaking());
        assert_eq!(voice.said_since(t0, Duration::ZERO), "a long answer");
        voice.cut();
        sp.wait();
        assert!(!voice.speaking());
        let n = played.lock().unwrap().len();
        assert!((1..1000).contains(&n), "{n} chunks played");
        // Speech queued after the cut plays again.
        sp.say(Arc::new(Beep), "b");
        sp.wait();
        assert_eq!(played.lock().unwrap().len(), n + 1);
        // The log remembers what was said, for the echo check.
        assert!(voice.said_since(t0, Duration::ZERO).contains("a long answer b"));
        assert_eq!(
            voice.said_since(Instant::now() + Duration::from_secs(5), Duration::ZERO),
            ""
        );
    }

    #[test]
    fn without_a_device_nothing_counts_as_spoken() {
        let t0 = Instant::now();
        let sp = Speaker::spawn(Box::new(|_| anyhow::bail!("no card")));
        sp.say(Arc::new(Beep), "a");
        sp.wait();
        assert!(sp.first_sound().is_none());
        assert_eq!(sp.voice().said_since(t0, Duration::from_secs(1)), "");
        assert!(!sp.voice().speaking());
    }
}
