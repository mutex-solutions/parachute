//! A risky step, asked aloud: the question is spoken and shown, and the first answer counts,
//! spoken, clicked in the pill, typed, or sent through the control socket.
//!
//! What the pill shows is the literal step; what is said is a short question
//! ([`parachute_core::agent::ask`]). The rules:
//!
//! - Only a clear yes that began after the question was heard lets the step through. Words
//!   recorded under Parachute's own voice never do.
//! - An answer that is neither yes nor no is asked again, once. Then the step is refused.
//! - A payment takes no spoken yes at all, only a click, a key or a typed line. A spoken no counts.
//! - A yes that was barely audible is asked again: it may come from the next room or a television.
//! - Silence until the time is up is "No answer", not a no.
//! - Stop, Esc and closing outrank every answer. With a pill, the pill decides which came first.
//! - A "stop" or a "no" that is still being said, or read, when a yes comes in another way (a
//!   click, a typed line) outranks it: the step waits for those words ([`HEAR_OUT`]).

use crate::ui::{self, APPROVAL_TIMEOUT, Card};
use parachute_core::agent::ask::{self, Consent};
use parachute_core::agent::policy::{About, Approver};
use parachute_core::agent::risk::printable;
use parachute_core::ui_event::{Refusal, UiEvent};
use parachute_voice::control::{Answer, Control, Phase};
use parachute_voice::hear::Heard;
use parachute_voice::session::{Ear, Mode};
use parachute_voice::speaker::Voice;
use parachute_voice::{pcm, utterance};
use std::cell::Cell;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

pub const YES: &str = "Okay.";
pub const NO: &str = "Okay, I won't.";
pub const NO_ANSWER: &str = "I got no answer, so I left it.";
/// The pill could not show the whole step, so nobody could know what they allowed.
pub const TOO_LONG: &str = "That's too long to show you in full, so I left it.";

/// How long an allowed step waits for words that began before it was allowed.
pub const HEAR_OUT: Duration = Duration::from_secs(3);

/// Says a line; the flag marks a fixed phrase, played from the cache.
pub type Say<'a> = &'a dyn Fn(&str, bool);

/// Asks about risky steps in a listening session.
pub struct VoiceStep<'a> {
    pub ear: &'a Ear,
    pub ctl: &'a Control,
    pub say: Say<'a>,
    /// Parachute's own voice: when was the question heard?
    pub voice: &'a Voice,
    /// Shows the step and gives the answer clicked there.
    pub show: &'a dyn Fn(&str, bool) -> Option<Card>,
    /// Lines typed in the terminal the session was started from, when that is where it asks.
    pub typed: Option<&'static Mutex<Receiver<String>>>,
    /// Set when a step was refused and the user was told so.
    pub refused: &'a Cell<bool>,
    /// How long the question waits when there is no pill to count down.
    pub wait: Duration,
}

/// How a question ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Yes,
    No,
    /// Time was up, or there was no clear answer.
    None,
    /// A yes to a step the pill could not show whole.
    TooLong,
    /// Stopped or closed.
    Over,
}

impl From<Refusal> for End {
    fn from(why: Refusal) -> Self {
        match why {
            Refusal::Said => Self::No,
            Refusal::NoAnswer => Self::None,
            Refusal::TooLong => Self::TooLong,
            Refusal::Stopped => Self::Over,
        }
    }
}

impl VoiceStep<'_> {
    fn over(&self) -> bool {
        let s = &self.ctl.signals;
        s.cancelled() || s.dismissed() || ui::stopped()
    }

    /// Whether `h` began before the question `asked` was heard: it answers something else.
    fn too_early(&self, h: &Heard, question: &str, since: Instant) -> bool {
        // Older than the question, spoken or only shown.
        if h.speech_start.is_some_and(|at| at < since) {
            return true;
        }
        let spoken = self
            .voice
            .spoken_between(since, Instant::now(), Duration::ZERO)
            .into_iter()
            .rev()
            .find(|p| p.text == question);
        match (spoken, h.speech_start) {
            (Some(p), Some(at)) => at < p.start,
            // Still waiting to be spoken. With no voice at all it was only shown.
            _ => self.voice.speaking(),
        }
    }

    fn typed_line(&self) -> Option<bool> {
        let rx = self.typed?.lock().unwrap_or_else(PoisonError::into_inner);
        rx.try_recv()
            .ok()
            .map(|l| matches!(l.trim().to_lowercase().as_str(), "y" | "yes"))
    }

    /// The pill says that it was stopped just before the stop itself arrives. Whoever ends the
    /// run must find it, or the end would look like a refusal nobody spoke about.
    fn pass_on_stop(&self) {
        let sig = &self.ctl.signals;
        for _ in 0..6 {
            if sig.cancelled() || sig.dismissed() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        if !ui::closed() {
            sig.cancel.store(true, Ordering::SeqCst);
        }
    }

    fn ask(&self, what: &str, about: &About, card: Option<&Card>) -> End {
        let sig = &self.ctl.signals;
        let mut question = ask::question(what, "", about);
        let short = question.clone();
        eprintln!("parachute listen: asking aloud: {question}");
        let mut asked = Instant::now();
        let deadline = asked + self.wait;
        (self.say)(&question, false);
        let (mut reasked, mut deaf) = (false, false);
        loop {
            // A click, a typed line, a message or the end of the time.
            let other = Cell::new(None);
            let done = || {
                if other.get().is_none() {
                    other.set(if self.over() {
                        Some(End::Over)
                    } else if let Some(reply) = card.and_then(|c| c.reply.try_recv().ok()) {
                        Some(reply.map_or_else(End::from, |()| End::Yes))
                    } else if let Some(a) = sig.take_answer() {
                        Some(match a {
                            Answer::Approve => self.settle(End::Yes, card),
                            Answer::Reject => self.settle(End::No, card),
                        })
                    } else if let Some(yes) = self.typed_line() {
                        Some(if yes { End::Yes } else { End::No })
                    } else if card.is_none() && Instant::now() >= deadline {
                        Some(End::None)
                    } else {
                        None
                    });
                }
                other.get().is_some()
            };
            let heard = if deaf {
                std::thread::sleep(Duration::from_millis(30));
                None
            } else {
                self.ear.next(&done)
            };
            if done() {
                let end = other.get().unwrap_or(End::Over);
                // These words are taken from the ear now, and nobody else will see them.
                if let Some(Ok(h)) = &heard
                    && end == End::Yes
                    && refuses(h, &short)
                {
                    eprintln!("parachute listen: answer heard with a yes: {:?} (no)", h.text);
                    return End::No;
                }
                return end;
            }
            let h = match heard {
                Some(Ok(h)) => h,
                Some(Err(e)) => {
                    eprintln!("parachute listen: could not transcribe the answer: {e:#}");
                    if !reasked {
                        reasked = true;
                        question = format!("{} {short}", ask::NOT_CLEAR);
                        asked = Instant::now();
                        (self.say)(&question, false);
                    }
                    continue;
                }
                // The source closed: the pill can still answer.
                None => {
                    deaf = true;
                    continue;
                }
            };
            // A stop is one whenever it was said, also behind an "umm" that was still being read.
            if utterance::stops_work(&h.text, false) && !h.over_own_voice {
                eprintln!("parachute listen: answer heard: {:?} (no)", h.text);
                return self.settle(End::No, card);
            }
            if self.too_early(&h, &question, asked) {
                eprintln!(
                    "parachute listen: said before the question, ignored: {:?}",
                    h.text
                );
                continue;
            }
            let answer = if utterance::stops_work(&h.text, false) {
                Consent::No
            } else {
                match ask::consent(&h.text, &short) {
                    Consent::Yes if h.over_own_voice => {
                        eprintln!("parachute listen: said over my own voice, no yes: {:?}", h.text);
                        Consent::Unclear
                    }
                    Consent::Yes if !pcm::said_to_the_microphone(&h.pcm) => {
                        eprintln!("parachute listen: too quiet for a yes: {:?}", h.text);
                        Consent::Unclear
                    }
                    Consent::Yes if about.payment => {
                        eprintln!("parachute listen: a payment needs a tap: {:?}", h.text);
                        question = ask::NEEDS_A_TAP.into();
                        asked = Instant::now();
                        (self.say)(&question, true);
                        continue;
                    }
                    c => c,
                }
            };
            eprintln!("parachute listen: answer heard: {:?} ({answer:?})", h.text);
            match answer {
                Consent::Yes => return self.settle(End::Yes, card),
                Consent::No => return self.settle(End::No, card),
                // A noise is no second try.
                Consent::Unclear if reasked && h.text.is_empty() => {}
                Consent::Unclear if reasked => return self.settle(End::None, card),
                Consent::Unclear => {
                    reasked = true;
                    question = format!("{} {short}", ask::NOT_CLEAR);
                    asked = Instant::now();
                    (self.say)(&question, false);
                }
            }
        }
    }

    /// Hands an answer that did not come from the pill to the pill. It knows about a Stop or a
    /// time-out that came first, and its word is final.
    fn settle(&self, end: End, card: Option<&Card>) -> End {
        let Some(card) = card else { return end };
        ui::emit(UiEvent::Answered {
            id: card.id,
            allow: end == End::Yes,
            said: end == End::No,
        });
        let reply = card.reply.recv_timeout(Duration::from_secs(2));
        match (end, reply.unwrap_or(Err(Refusal::NoAnswer))) {
            (_, Err(Refusal::Stopped)) => End::Over,
            (End::Yes, Err(why)) => why.into(),
            (end, _) => end,
        }
    }
}

/// Whether `h`, heard together with a yes that came another way, takes that yes back: a stop, a
/// "Wait!" or a no in the user's own voice.
pub fn refuses(h: &Heard, question: &str) -> bool {
    !h.over_own_voice
        && (utterance::halts_work(&h.text, false) || ask::consent(&h.text, question) == Consent::No)
}

impl Approver for VoiceStep<'_> {
    fn approve(&mut self, what: &str) -> bool {
        self.approve_about(what, &About::default())
    }

    fn approve_about(&mut self, what: &str, about: &About) -> bool {
        if self.over() {
            return false;
        }
        self.ctl.set(Phase::Confirming);
        self.ear.catch_up();
        self.ear.set_mode(Mode::Reply);
        eprintln!("parachute listen: asking: {}", printable(what));
        let card = (self.show)(what, about.payment);
        if let Some(typed) = self.typed {
            // Typed before the question: no answer to it.
            let rx = typed.lock().unwrap_or_else(PoisonError::into_inner);
            while rx.try_recv().is_ok() {}
            eprint!("{}", crate::approval_question(what));
        }
        let mut end = self.ask(what, about, card.as_ref());
        // The question may still be playing when a click answers it. After a stop the session
        // cuts it itself, and what plays now may be its "Okay, stopped".
        if !self.over() || self.ctl.signals.dismissed() {
            self.voice.cut();
        }
        // "Stop" may have begun before a click allowed the step, or stand behind a "Yes." No step
        // runs until it is read.
        if end == End::Yes {
            let heard = self.ear.hear_out(HEAR_OUT, &|| self.over());
            if heard.said.iter().any(|t| ask::consent(t, "") == Consent::No) {
                end = End::No;
            } else if heard.failed {
                end = End::None; // It may have been a stop.
            }
        }
        self.ctl.set(Phase::Working);
        self.ear.set_mode(Mode::Work);
        // "Yes. Wait, stop!": both can come in one go.
        self.ear.catch_up();
        // A no, a stop or a close that came with the answer outranks it.
        if self.ctl.signals.take_answer() == Some(Answer::Reject) && end == End::Yes {
            end = End::No;
        }
        if end == End::Over {
            self.pass_on_stop();
        }
        if self.over() {
            end = End::Over;
        }
        eprintln!(
            "parachute listen: step {}",
            match end {
                End::Yes => "allowed",
                End::No => "refused",
                End::None => "not allowed: no answer",
                End::TooLong => "not allowed: too long to show",
                End::Over => "not allowed",
            }
        );
        match end {
            End::Yes => (self.say)(YES, true),
            End::No => (self.say)(NO, true),
            End::None => (self.say)(NO_ANSWER, true),
            End::TooLong => (self.say)(TOO_LONG, true),
            End::Over => {}
        }
        self.refused.set(!matches!(end, End::Yes | End::Over));
        end == End::Yes
    }
}

/// The lines typed on standard input. One reader for the whole process: a read cannot be taken
/// back when the answer came another way.
pub fn typed_lines() -> &'static Mutex<Receiver<String>> {
    static LINES: OnceLock<Mutex<Receiver<String>>> = OnceLock::new();
    LINES.get_or_init(|| {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            for line in std::io::stdin().lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        Mutex::new(rx)
    })
}

/// The time a question waits.
pub const WAIT: Duration = APPROVAL_TIMEOUT;

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;
    use parachute_voice::clock::Clock;
    use parachute_voice::control::{self, Claim};
    use parachute_voice::hear::{HearOptions, Paced};
    use parachute_voice::stt::Stt;
    use std::cell::RefCell;
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;

    const STEP: &str = "run `rm -rf ~/secret-plans`";
    const QUESTION: &str = "I won't read the name out, so look at the pill first. Delete something and everything in it for good?";

    /// Hears one of its texts by how loud the recording is.
    struct ByLoudness(Vec<(i16, &'static str)>);
    impl Stt for ByLoudness {
        fn name(&self) -> &str {
            "loudness"
        }
        fn stays_local(&self) -> bool {
            true
        }
        fn transcribe(&self, pcm: &[i16], _: u32) -> Result<String> {
            let peak = pcm.iter().map(|s| s.saturating_abs()).max().unwrap_or(0);
            let text = self.0.iter().find(|(amp, _)| *amp == peak);
            Ok(text.map_or("", |(_, t)| t).to_string())
        }
    }

    fn sound(ms: usize, amp: i16) -> Vec<i16> {
        (0..ms * 16)
            .map(|i| if i % 80 < 40 { amp } else { -amp })
            .collect()
    }

    /// One word, then the quiet that ends the turn.
    fn word(amp: i16) -> Vec<i16> {
        [sound(120, 0), sound(360, amp), sound(900, 0)].concat()
    }

    /// Says a word in real time, as a microphone hears it: when it began counts.
    fn speak(mic: &Paced, amp: i16) -> bool {
        in_real_time(mic, &word(amp))
    }

    fn in_real_time(mic: &Paced, sound: &[i16]) -> bool {
        sound.chunks(320).all(|c| {
            std::thread::sleep(Duration::from_millis(20));
            mic.send(c)
        })
    }

    /// The session around a question.
    struct Scene<'a> {
        /// (loudness, what the speech-to-text makes of it)
        hears: Vec<(i16, &'static str)>,
        voice: Voice,
        card: RefCell<Option<Card>>,
        /// Heard before the question, and still waiting to be read.
        leftover: Option<i16>,
        /// `parachute listen --once`.
        once: bool,
        typed: Option<&'static Mutex<Receiver<String>>>,
        wait: Duration,
        /// The step moves money.
        payment: bool,
        /// Runs each time something is said: the text, the microphone, the control socket.
        on_say: &'a dyn Fn(&str, &Paced, &Path),
    }

    fn silence(_: &str, _: &Paced, _: &Path) {}

    impl Default for Scene<'_> {
        fn default() -> Self {
            Self {
                hears: Vec::new(),
                voice: Voice::silent(),
                card: RefCell::new(None),
                leftover: None,
                once: false,
                typed: None,
                wait: Duration::from_millis(2500),
                payment: false,
                on_say: &silence,
            }
        }
    }

    impl Scene<'_> {
        /// (allowed, what was said, whether the end was told)
        fn run(self) -> (bool, Vec<String>, bool) {
            static N: AtomicUsize = AtomicUsize::new(0);
            let dir = Path::new("../../target/tmp"); // short: a socket path
            std::fs::create_dir_all(dir).unwrap();
            let n = N.fetch_add(1, Ordering::SeqCst);
            let p = dir.join(format!("step-{}-{n}.sock", std::process::id()));
            let Claim::Owner(ctl) = control::claim(&p, "toggle").unwrap() else {
                panic!("the socket is taken")
            };
            let (mic, rx) = Paced::new(&Clock::default());
            let opts = HearOptions {
                voice: Some(self.voice.clone()),
                once: self.once,
                ..HearOptions::default()
            };
            let ear = Ear::spawn(
                rx,
                Arc::new(ByLoudness(self.hears)),
                opts,
                ctl.stop.clone(),
                ctl.signals.cancel.clone(),
            );
            ctl.set(Phase::Working);
            ear.work(None);
            if let Some(amp) = self.leftover {
                ear.set_mode(Mode::Reply);
                assert!(speak(&mic, amp));
                std::thread::sleep(Duration::from_millis(300));
            }
            let said = RefCell::new(Vec::new());
            let refused = Cell::new(false);
            let say = |text: &str, _: bool| {
                said.borrow_mut().push(text.to_string());
                (self.on_say)(text, &mic, &p);
            };
            let allowed = VoiceStep {
                ear: &ear,
                ctl: &ctl,
                say: &say,
                voice: &self.voice,
                show: &|_, _| self.card.borrow_mut().take(),
                typed: self.typed,
                refused: &refused,
                wait: self.wait,
            }
            .approve_about(
                STEP,
                &About {
                    payment: self.payment,
                    ..About::default()
                },
            );
            drop(ear);
            (allowed, said.into_inner(), refused.get())
        }
    }

    /// Each question is answered with the next of `answers` (loudnesses).
    fn answers(hears: &[(i16, &'static str)], answers: &[i16]) -> (bool, Vec<String>, bool) {
        let next = Cell::new(0);
        Scene {
            hears: hears.to_vec(),
            wait: Duration::from_secs(8),
            on_say: &|text, mic, _| {
                if text.ends_with('?')
                    && let Some(amp) = answers.get(next.replace(next.get() + 1))
                {
                    assert!(speak(mic, *amp));
                    // An unfinished sentence ends only after 1600 ms, and a microphone never pauses.
                    in_real_time(mic, &sound(900, 0));
                }
            },
            ..Scene::default()
        }
        .run()
    }

    fn again() -> String {
        format!("{} {QUESTION}", ask::NOT_CLEAR)
    }

    #[test]
    fn a_spoken_yes_allows_the_step_and_the_command_is_not_read_out() {
        let (ok, said, refused) = answers(&[(8000, "Yes.")], &[8000]);
        assert!(ok && !refused);
        assert_eq!(said, [QUESTION, YES]);
        assert!(
            !said.iter().any(|s| s.contains("secret") || s.contains("rm")),
            "{said:?}"
        );
    }

    /// prepub-voice-safety C1, prepub-astra C2: these deleted a folder.
    #[test]
    fn small_talk_and_a_cut_off_sentence_allow_nothing() {
        for words in ["Fine, thank you.", "Yes, the", "Right, thanks."] {
            let (ok, said, _) = answers(&[(8000, words)], &[8000, 8000]);
            assert!(!ok, "{words}");
            assert_eq!(said, [QUESTION.to_string(), again(), NO_ANSWER.into()], "{words}");
        }
    }

    #[test]
    fn a_barely_audible_yes_is_asked_again_and_allows_nothing() {
        // 300 is about -41 dBFS: the turn detection hears it, but nobody said it to this computer.
        let (ok, said, _) = answers(&[(300, "Yes.")], &[300, 300]);
        assert!(!ok);
        assert_eq!(said, [QUESTION.to_string(), again(), NO_ANSWER.into()]);
        let (ok, _, _) = answers(&[(300, "Yes."), (8000, "Yes.")], &[300, 8000]);
        assert!(ok, "said again, aloud");
    }

    #[test]
    fn a_payment_takes_a_tap_and_no_spoken_yes() {
        let run = |word: &'static str, card: Option<Card>| {
            Scene {
                hears: vec![(8000, word)],
                payment: true,
                wait: Duration::from_millis(4000),
                card: RefCell::new(card),
                on_say: &|text, mic, _| {
                    if text.ends_with('?') {
                        assert!(speak(mic, 8000));
                    }
                },
                ..Scene::default()
            }
            .run()
        };
        let (ok, said, _) = run("Yes.", None);
        assert!(!ok, "{said:?}");
        assert!(
            said[0].starts_with("This is a payment, so it needs a tap on the pill."),
            "{said:?}"
        );
        assert_eq!(said[1..], [ask::NEEDS_A_TAP, NO_ANSWER]);
        let (ok, said, _) = run("No.", None);
        assert!(!ok && said.last().is_some_and(|s| s == NO), "{said:?}");
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(2200));
            tx.send(Ok(()))
        });
        let (ok, said, _) = run("Yes.", Some(Card { id: 1, reply: rx }));
        assert!(ok, "the tap: {said:?}");
        assert_eq!(said[1..], [ask::NEEDS_A_TAP, YES]);
    }

    #[test]
    fn a_spoken_no_or_stop_refuses() {
        for no in [
            "No.",
            "Stop.",
            "Cancel that.",
            "Wait, stop.",
            "No, don't do that.",
        ] {
            let (ok, said, refused) = answers(&[(8000, no)], &[8000]);
            assert!(!ok && refused, "{no}");
            assert_eq!(said, [QUESTION, NO], "{no}");
        }
    }

    #[test]
    fn an_unclear_answer_is_asked_once_more() {
        let hears = [(8000, "The weather is nice."), (5000, "Yes.")];
        let (ok, said, _) = answers(&hears, &[8000, 5000]);
        assert!(ok);
        assert_eq!(said, [QUESTION.to_string(), again(), YES.into()]);
        let (ok, said, _) = answers(&hears, &[8000, 8000, 5000]);
        assert!(!ok, "asked twice at most");
        assert_eq!(said, [QUESTION.to_string(), again(), NO_ANSWER.into()]);
    }

    #[test]
    fn silence_is_no_answer_and_not_a_no() {
        let (ok, said, refused) = Scene::default().run();
        assert!(!ok && refused);
        assert_eq!(said, [QUESTION, NO_ANSWER]);
    }

    #[test]
    fn a_stop_or_a_close_outranks_a_yes() {
        for msg in ["dismiss", "toggle", "stop"] {
            let (ok, said, _) = Scene {
                hears: vec![(8000, "Yes.")],
                on_say: &|text, mic, p| {
                    if text == QUESTION {
                        control::send(p, msg).unwrap();
                        assert!(speak(mic, 8000));
                    }
                },
                ..Scene::default()
            }
            .run();
            assert!(!ok, "{msg}");
            assert!(!said.contains(&YES.to_string()), "{msg}: {said:?}");
        }
    }

    #[test]
    fn a_yes_that_began_before_the_question_was_heard_is_no_answer() {
        let voice = Voice::silent();
        let (ok, said, _) = Scene {
            hears: vec![(8000, "Yes.")],
            voice: voice.clone(),
            on_say: &|text, mic, _| {
                if text == QUESTION {
                    // The voice takes a moment; the yes comes first.
                    assert!(speak(mic, 8000));
                    let now = Instant::now();
                    voice.note(QUESTION, now, Some(now));
                }
            },
            ..Scene::default()
        }
        .run();
        assert!(!ok, "{said:?}");
        assert_eq!(said, [QUESTION, NO_ANSWER]);
    }

    #[test]
    fn its_own_voice_is_never_the_answer() {
        // Whatever the speech-to-text makes of the loudspeaker, also a plain yes.
        for echo in [
            QUESTION,
            "that deletes files",
            "Yes.",
            "Sorry, I didn't catch that.",
        ] {
            let voice = Voice::silent();
            let (ok, said, _) = Scene {
                hears: vec![(8000, echo)],
                voice: voice.clone(),
                on_say: &|text, mic, _| {
                    if text.ends_with('?') {
                        voice.note(text, Instant::now(), None); // it is still speaking
                        assert!(speak(mic, 8000));
                    }
                },
                ..Scene::default()
            }
            .run();
            assert!(!ok, "{echo}: {said:?}");
        }
    }

    #[test]
    fn a_click_answers_too() {
        for allow in [true, false] {
            let (tx, rx) = channel();
            let (ok, said, _) = Scene {
                card: RefCell::new(Some(Card { id: 1, reply: rx })),
                on_say: &|text, _, _| {
                    if text == QUESTION {
                        tx.send(if allow { Ok(()) } else { Err(Refusal::Said) }).unwrap();
                    }
                },
                ..Scene::default()
            }
            .run();
            assert_eq!(ok, allow);
            assert_eq!(said, [QUESTION, if allow { YES } else { NO }]);
        }
    }

    #[test]
    fn the_pill_has_the_last_word_on_a_spoken_yes() {
        // It closed the question for a reason of its own, and that is what the user is told.
        for (why, told) in [
            (Refusal::TooLong, Some(TOO_LONG)),
            (Refusal::NoAnswer, Some(NO_ANSWER)),
            (Refusal::Said, Some(NO)),
            (Refusal::Stopped, None),
        ] {
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(1800));
                tx.send(Err(why))
            });
            let (ok, said, refused) = Scene {
                hears: vec![(8000, "Yes.")],
                card: RefCell::new(Some(Card { id: 1, reply: rx })),
                on_say: &|text, mic, _| {
                    if text == QUESTION {
                        assert!(speak(mic, 8000));
                    }
                },
                ..Scene::default()
            }
            .run();
            assert!(!ok, "{why:?}");
            assert_eq!(refused, why != Refusal::Stopped, "a stop is told as a stop");
            let expected: Vec<&str> = std::iter::once(QUESTION).chain(told).collect();
            assert_eq!(said, expected, "{why:?}");
        }
    }

    #[test]
    fn a_stop_said_before_the_question_was_asked_again_counts() {
        let first = Cell::new(true);
        let (ok, said, _) = Scene {
            hears: vec![(8000, "Umm."), (5000, "Stop.")],
            wait: Duration::from_secs(8),
            on_say: &|text, mic, _| {
                if text == QUESTION && first.replace(false) {
                    // Both are said before it asks again.
                    assert!(speak(mic, 8000) && speak(mic, 5000));
                }
            },
            ..Scene::default()
        }
        .run();
        assert!(!ok);
        assert_eq!(said, [QUESTION.to_string(), again(), NO.into()]);
    }

    #[test]
    fn a_second_yes_to_the_step_before_does_not_allow_this_one() {
        let (ok, said, _) = Scene {
            hears: vec![(8000, "Yes.")],
            leftover: Some(8000),
            ..Scene::default()
        }
        .run();
        assert!(!ok, "{said:?}");
        assert_eq!(said, [QUESTION, NO_ANSWER]);
    }

    #[test]
    fn a_stop_waiting_behind_the_last_answer_is_not_lost() {
        let (ok, said, _) = Scene {
            hears: vec![(8000, "Wait, stop.")],
            leftover: Some(8000),
            ..Scene::default()
        }
        .run();
        assert!(!ok);
        assert!(!said.contains(&YES.to_string()), "{said:?}");
    }

    /// A sound of `ms`, in real time.
    fn hum(mic: &Paced, ms: usize, amp: i16) -> bool {
        sound(ms, amp).chunks(320).all(|c| {
            std::thread::sleep(Duration::from_millis(20));
            mic.send(c)
        })
    }

    #[test]
    fn a_stop_or_a_no_begun_before_the_click_outranks_it() {
        for (word, once) in [
            ("Stop.", false),
            ("No.", false),
            ("Wait!", false),
            ("Stop.", true),
            ("No.", true),
        ] {
            let (tx, rx) = channel();
            let (ok, said, _) = std::thread::scope(|scope| {
                Scene {
                    hears: vec![(8000, word)],
                    once,
                    card: RefCell::new(Some(Card { id: 1, reply: rx })),
                    on_say: &|text, mic, _| {
                        if text == QUESTION {
                            // The word is half said when the click comes; the rest follows it.
                            assert!(hum(mic, 200, 0) && hum(mic, 400, 8000));
                            tx.send(Ok(())).unwrap();
                            let mic = mic.clone();
                            scope.spawn(move || hum(&mic, 1500, 0));
                        }
                    },
                    ..Scene::default()
                }
                .run()
            });
            assert!(!ok, "{word} once={once}: {said:?}");
            assert!(!said.contains(&YES.to_string()), "{word}: {said:?}");
        }
    }

    #[test]
    fn a_no_right_behind_a_yes_takes_it_back() {
        for (second, once) in [("No.", false), ("Wait, stop.", false), ("No.", true)] {
            let (ok, said, _) = Scene {
                hears: vec![(8000, "Yes."), (5000, second)],
                once,
                on_say: &|text, mic, _| {
                    if text == QUESTION {
                        // Both are read before anyone asks for them.
                        assert!(speak(mic, 8000) && speak(mic, 5000));
                    }
                },
                ..Scene::default()
            }
            .run();
            assert!(!ok, "{second}: {said:?}");
            assert!(!said.contains(&YES.to_string()), "{second}: {said:?}");
        }
    }

    #[test]
    fn a_stop_that_was_read_before_a_typed_yes_outranks_it() {
        for word in ["Stop.", "Wait!", "No."] {
            let (tx, rx) = channel();
            let (ok, said, _) = Scene {
                hears: vec![(8000, word)],
                typed: Some(Box::leak(Box::new(Mutex::new(rx)))),
                on_say: &|text, mic, _| {
                    if text == QUESTION {
                        // Both wait for the question to be over.
                        assert!(speak(mic, 8000));
                        tx.send("yes".into()).unwrap();
                    }
                },
                ..Scene::default()
            }
            .run();
            assert!(!ok, "{word}: {said:?}");
            assert_eq!(said, [QUESTION, NO], "{word}");
        }
    }
}
